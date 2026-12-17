use crate::compare::{read_reg_json, CompareInput, CompareOutput};
use anyhow::{Context, Result};
use once_cell::sync::OnceCell;
use std::fs;
use wasmtime::{
    Config, Engine, InstancePre, Linker, Module, Store, StoreLimits, StoreLimitsBuilder,
};
use wasmtime_wasi::{
    p1::{self, WasiP1Ctx},
    p2::pipe::MemoryOutputPipe,
    FsPerms, WasiCtxBuilder,
};

#[path = "../guest/src/options.rs"]
mod options;

struct State {
    wasi: WasiP1Ctx,
    limits: StoreLimits,
}

static PRE: OnceCell<InstancePre<State>> = OnceCell::new();

fn compile() -> Result<InstancePre<State>> {
    let mut config = Config::new();
    config.consume_fuel(true);
    if cfg!(debug_assertions) {
        config.cranelift_opt_level(wasmtime::OptLevel::None);
    }
    let engine = Engine::new(&config)?;
    let module = Module::new(&engine, include_bytes!("../guest/reg.wasm"))?;
    let mut linker = Linker::new(&engine);
    p1::add_to_linker_sync(&mut linker, |s: &mut State| &mut s.wasi)?;
    Ok(linker.instantiate_pre(&module)?)
}

const MEMORY: usize = 2 << 30;
const FUEL: u64 = 500_000_000_000_000;

// Only compiled code is cached. Each call creates a private memory, WASI
// descriptor table, stderr buffer and fuel budget.
fn execute(
    mut builder: WasiCtxBuilder,
    options: &str,
    phase: &str,
    memory: usize,
    fuel: u64,
) -> Result<u64> {
    let pre = PRE.get_or_try_init(compile)?;
    let stderr = MemoryOutputPipe::new(1024 * 1024);
    let wasi = builder
        .arg("reg")
        .arg(options)
        .arg(phase)
        .stderr(stderr.clone())
        .build_p1();
    let limits = StoreLimitsBuilder::new()
        .memory_size(memory)
        .memories(1)
        .build();
    let mut store = Store::new(pre.module().engine(), State { wasi, limits });
    store.limiter(|s| &mut s.limits);
    store.set_fuel(fuel)?;
    let instance = pre.instantiate(&mut store)?;
    instance
        .get_typed_func::<(), ()>(&mut store, "_start")?
        .call(&mut store, ())
        .map_err(anyhow::Error::from)
        .with_context(|| {
            format!(
                "WASM {phase} failed: {}",
                String::from_utf8_lossy(&stderr.contents())
                    .as_ref()
                    .escape_default()
            )
        })?;
    Ok(store.get_fuel()?)
}

pub fn run(input: &CompareInput) -> Result<CompareOutput> {
    Ok(run_counted(input)?.0)
}

fn run_counted(input: &CompareInput) -> Result<(CompareOutput, usize)> {
    let options = options::ComparisonOptions {
        url_prefix: input.url_prefix.clone(),
        threshold_pixel: input.threshold_pixel,
        threshold_rate: input.threshold_rate,
        matching_threshold: input.matching_threshold,
        enable_antialias: input.enable_antialias,
    };

    // Never mount the report parent: it also contains the staged input directories.
    let reports = tempfile::tempdir()?;
    fs::create_dir_all(&input.diff_dir)?;
    let options = serde_json::to_string(&options)?;
    let plan = tempfile::tempdir()?;
    let inputs = |builder: &mut WasiCtxBuilder| -> Result<()> {
        builder
            .preopened_dir(&input.actual_dir, "/1_actual", FsPerms::ReadOnly)?
            .preopened_dir(&input.expected_dir, "/2_expected", FsPerms::ReadOnly)?;
        Ok(())
    };
    let outputs = |builder: &mut WasiCtxBuilder| -> Result<()> {
        builder
            .preopened_dir(&input.diff_dir, "/0_diff", FsPerms::ReadWrite)?
            .preopened_dir(reports.path(), "/report", FsPerms::ReadWrite)?;
        Ok(())
    };
    let mut planner = WasiCtxBuilder::new();
    inputs(&mut planner)?;
    outputs(&mut planner)?;
    planner.preopened_dir(plan.path(), "/plan", FsPerms::ReadWrite)?;
    let remaining = execute(planner, &options, "plan", MEMORY, FUEL)?;
    let mut count = 0;
    if plan.path().join("images.json").try_exists()? {
        let left = tempfile::tempdir()?;
        let right = tempfile::tempdir()?;
        let worker = |name: &str, dir: &tempfile::TempDir| {
            let mut ctx = WasiCtxBuilder::new();
            inputs(&mut ctx)?;
            ctx.preopened_dir(plan.path(), "/plan", FsPerms::ReadOnly)?
                .preopened_dir(dir.path(), "/work", FsPerms::ReadWrite)?;
            execute(ctx, &options, name, MEMORY / 2, remaining / 3)
        };
        // The caller is already on Tokio's blocking pool. Join the other
        // worker even on error, before removing either temporary directory.
        std::thread::scope(|scope| -> Result<()> {
            let handle = std::thread::Builder::new()
                .name("reg-left".into())
                .spawn_scoped(scope, || worker("left", &left))?;
            let second = worker("right", &right);
            handle
                .join()
                .map_err(|_| anyhow::anyhow!("comparison worker panicked"))??;
            second?;
            Ok(())
        })?;
        count = 2;
        let mut merge = WasiCtxBuilder::new();
        outputs(&mut merge)?;
        merge
            .preopened_dir(plan.path(), "/plan", FsPerms::ReadOnly)?
            .preopened_dir(left.path(), "/left", FsPerms::ReadOnly)?
            .preopened_dir(right.path(), "/right", FsPerms::ReadOnly)?;
        execute(merge, &options, "merge", MEMORY, remaining / 3)?;
    }
    tracing::info!(workers = count, "WASI comparison completed");
    let json = reports.path().join("reg.json");
    let html = reports.path().join("report.html");
    for file in [&json, &html] {
        anyhow::ensure!(
            file.symlink_metadata()?.is_file(),
            "expected regular guest report"
        );
    }
    let output = read_reg_json(&json)?;
    for (source, target) in [(json, &input.json), (html, &input.report)] {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(source, target)?;
    }
    Ok((output, count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_uses_private_memory_and_only_preview_one_imports() -> Result<()> {
        let module = PRE.get_or_try_init(compile)?.module();
        assert!(module
            .imports()
            .all(|i| i.module() == "wasi_snapshot_preview1"));
        let memory = module.get_export("memory").context("missing memory")?;
        assert!(!memory.memory().context("expected memory")?.is_shared());
        Ok(())
    }

    #[test]
    fn isolated_workers_merge_odd_pairs_and_oversized_runs_stay_serial() -> Result<()> {
        let root = tempfile::tempdir()?;
        let input = CompareInput {
            actual_dir: root.path().join("actual"),
            expected_dir: root.path().join("expected"),
            diff_dir: root.path().join("diff"),
            json: root.path().join("reg.json"),
            report: root.path().join("report.html"),
            url_prefix: String::new(),
            threshold_pixel: None,
            threshold_rate: 0.0,
            matching_threshold: 0.0,
            enable_antialias: false,
        };
        fs::create_dir(&input.actual_dir)?;
        fs::create_dir(&input.expected_dir)?;
        for i in 0..5 {
            let name = format!("{i}.png");
            fs::write(input.actual_dir.join(&name), include_bytes!("../logo.png"))?;
            fs::write(
                input.expected_dir.join(&name),
                include_bytes!("../images/sample.png"),
            )?;
        }
        fs::write(input.actual_dir.join("1.png"), b"bad png")?;
        fs::copy(
            input.actual_dir.join("2.png"),
            input.expected_dir.join("2.png"),
        )?;
        let (parallel, count) = run_counted(&input)?;
        assert_eq!(count, 2);
        assert_eq!(parallel.passed_items, ["2.png"]);
        assert_eq!(parallel.failed_items, ["0.png", "1.png", "3.png", "4.png"]);
        assert_eq!(parallel.diff_items, ["0.webp", "3.webp", "4.webp"]);
        for dir in [&input.actual_dir, &input.expected_dir] {
            fs::write(
                dir.join("large.png"),
                include_bytes!("../tests/fixtures/oversized-actual.png"),
            )?;
        }
        let (serial, count) = run_counted(&input)?;
        assert_eq!(count, 0);
        assert_eq!(parallel.failed_items, serial.failed_items);
        assert_eq!(serial.passed_items, ["2.png", "large.png"]);
        Ok(())
    }
}

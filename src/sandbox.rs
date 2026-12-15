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

pub fn run(input: &CompareInput) -> Result<CompareOutput> {
    let options = options::ComparisonOptions {
        url_prefix: input.url_prefix.clone(),
        threshold_pixel: input.threshold_pixel,
        threshold_rate: input.threshold_rate,
        matching_threshold: input.matching_threshold,
        enable_antialias: input.enable_antialias,
    };
    let pre = PRE.get_or_try_init(compile)?;
    // Never mount the report parent: it also contains the staged input directories.
    let reports = tempfile::tempdir()?;
    fs::create_dir_all(&input.diff_dir)?;
    let stderr = MemoryOutputPipe::new(1024 * 1024);
    let wasi = WasiCtxBuilder::new()
        .arg("reg")
        .arg(serde_json::to_string(&options)?)
        .stderr(stderr.clone())
        .preopened_dir(&input.actual_dir, "/1_actual", FsPerms::ReadOnly)?
        .preopened_dir(&input.expected_dir, "/2_expected", FsPerms::ReadOnly)?
        .preopened_dir(&input.diff_dir, "/0_diff", FsPerms::ReadWrite)?
        .preopened_dir(reports.path(), "/report", FsPerms::ReadWrite)?
        .build_p1();
    let limits = StoreLimitsBuilder::new()
        .memory_size(2 << 30)
        .memories(1)
        .build();
    let mut store = Store::new(pre.module().engine(), State { wasi, limits });
    store.limiter(|s| &mut s.limits);
    store.set_fuel(500_000_000_000_000)?;
    let instance = pre.instantiate(&mut store)?;
    instance
        .get_typed_func::<(), ()>(&mut store, "_start")?
        .call(&mut store, ())
        .map_err(anyhow::Error::from)
        .with_context(|| {
            format!(
                "WASM comparison failed: {}",
                String::from_utf8_lossy(&stderr.contents())
                    .as_ref()
                    .escape_default()
            )
        })?;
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
    Ok(output)
}

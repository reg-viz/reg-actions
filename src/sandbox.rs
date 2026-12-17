use crate::compare::{read_reg_json, CompareInput, CompareOutput};
use anyhow::{Context, Result};
use once_cell::sync::OnceCell;
use std::{fs, sync::mpsc, thread};
use wasmtime::{Caller, Config, Engine, InstancePre, Linker, Module, SharedMemory, Store};
use wasmtime_wasi::{
    p1::{self, WasiP1Ctx},
    p2::pipe::MemoryOutputPipe,
    FsPerms, WasiCtxBuilder,
};

#[path = "../guest/src/options.rs"]
mod options;

const WORKERS: usize = 2;
const FUEL: u64 = 500_000_000_000_000;

struct State {
    wasi: WasiP1Ctx,
    // Only the coordinator gets worker slots. Child stores cannot spawn.
    workers: Vec<WasiP1Ctx>,
    pre: Option<InstancePre<State>>,
    done: mpsc::Sender<Result<usize>>,
}

static MODULE: OnceCell<Module> = OnceCell::new();

fn compile() -> Result<Module> {
    let mut config = Config::new();
    config
        .consume_fuel(true)
        .wasm_threads(true)
        .shared_memory(true);
    if cfg!(debug_assertions) {
        config.cranelift_opt_level(wasmtime::OptLevel::None);
    }
    let engine = Engine::new(&config)?;
    Ok(Module::new(&engine, include_bytes!("../guest/reg.wasm"))?)
}

fn spawn_worker(mut caller: Caller<'_, State>, arg: i32) -> wasmtime::Result<i32> {
    if caller.data().workers.is_empty() {
        return Ok(-1);
    }
    // Transfer fuel from the coordinator so spawning cannot increase the budget.
    let fuel = FUEL / (WORKERS as u64 + 1);
    let Some(remaining) = caller.get_fuel()?.checked_sub(fuel) else {
        return Ok(-1);
    };
    caller.set_fuel(remaining)?;
    let state = caller.data_mut();
    let Some(wasi) = state.workers.pop() else {
        return Ok(-1);
    };
    let id = (WORKERS - state.workers.len()) as i32;
    let pre = state.pre.as_ref().unwrap().clone();
    let done = state.done.clone();
    thread::Builder::new()
        .name(format!("reg-worker-{id}"))
        .spawn(move || {
            let result = (|| -> Result<usize> {
                let state = State {
                    wasi,
                    workers: vec![],
                    pre: None,
                    done: done.clone(),
                };
                let mut store = Store::new(pre.module().engine(), state);
                store.set_fuel(fuel)?;
                let instance = pre.instantiate(&mut store)?;
                instance
                    .get_typed_func::<(i32, i32), ()>(&mut store, "wasi_thread_start")?
                    .call(&mut store, (id, arg))?;
                Ok(0)
            })();
            let _ = done.send(result.context("WASI worker failed"));
        })?;
    Ok(id)
}

fn execute(wasi: WasiP1Ctx, workers: Vec<WasiP1Ctx>) -> Result<usize> {
    let module = MODULE.get_or_try_init(compile)?;
    let engine = module.engine();
    let (done, events) = mpsc::channel();
    let mut store = Store::new(
        engine,
        State {
            wasi,
            workers,
            pre: None,
            done: done.clone(),
        },
    );
    let ty = module
        .imports()
        .find(|i| i.module() == "env" && i.name() == "memory")
        .map(|i| i.ty())
        .context("missing shared memory")?;
    let ty = ty.memory().context("invalid memory import")?;
    anyhow::ensure!(
        ty.is_shared() && ty.maximum() == Some(32768),
        "expected 2 GiB shared memory limit"
    );
    let memory = SharedMemory::new(engine, ty.clone())?;
    let mut linker = Linker::new(engine);
    p1::add_to_linker_sync(&mut linker, |s: &mut State| &mut s.wasi)?;
    linker.define(&store, "env", "memory", memory)?;
    linker.func_wrap("wasi", "thread-spawn", spawn_worker)?;
    let pre = linker.instantiate_pre(module)?;
    store.data_mut().pre = Some(pre.clone());
    store.set_fuel(FUEL)?;
    // A trapped worker cannot notify Rayon's sleeping coordinator. Listen
    // for any trap independently of the guest's own synchronization.
    thread::Builder::new()
        .name("reg-coordinator".into())
        .spawn(move || {
            let result = (|| -> Result<usize> {
                let instance = pre.instantiate(&mut store)?;
                instance
                    .get_typed_func::<(), ()>(&mut store, "_start")?
                    .call(&mut store, ())?;
                Ok(1 + WORKERS - store.data().workers.len())
            })();
            let _ = done.send(result);
        })?;
    let mut expected = 0;
    for finished in 1..=WORKERS + 1 {
        expected += events.recv()??;
        if finished == expected {
            return Ok(finished - 1);
        }
    }
    anyhow::bail!("missing comparison coordinator")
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
    let stderr = MemoryOutputPipe::new(1024 * 1024);
    let context = || -> Result<WasiP1Ctx> {
        Ok(WasiCtxBuilder::new()
            .arg("reg")
            .arg(serde_json::to_string(&options)?)
            .stderr(stderr.clone())
            .preopened_dir(&input.actual_dir, "/1_actual", FsPerms::ReadOnly)?
            .preopened_dir(&input.expected_dir, "/2_expected", FsPerms::ReadOnly)?
            .preopened_dir(&input.diff_dir, "/0_diff", FsPerms::ReadWrite)?
            .preopened_dir(reports.path(), "/report", FsPerms::ReadWrite)?
            .build_p1())
    };
    let workers = (0..WORKERS)
        .map(|_| context())
        .collect::<Result<Vec<_>>>()?;
    let count = execute(context()?, workers).with_context(|| {
        format!(
            "WASM comparison failed: {}",
            String::from_utf8_lossy(&stderr.contents())
                .as_ref()
                .escape_default()
        )
    })?;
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
    fn two_workers_complete_multiple_batches_and_oversized_runs_stay_serial() -> Result<()> {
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
        let (parallel, count) = run_counted(&input)?;
        assert_eq!(count, 2);
        assert_eq!(parallel.diff_items.len(), 5);
        for dir in [&input.actual_dir, &input.expected_dir] {
            fs::write(
                dir.join("large.png"),
                include_bytes!("../tests/fixtures/oversized-actual.png"),
            )?;
        }
        let (serial, count) = run_counted(&input)?;
        assert_eq!(count, 0);
        assert_eq!(parallel.failed_items, serial.failed_items);
        assert_eq!(serial.passed_items, ["large.png"]);
        Ok(())
    }
}

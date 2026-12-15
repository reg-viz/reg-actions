//! Only byte buffers cross this boundary. No WASI context, file descriptors or environment.
use super::{DiffImageFormat, Options};
use anyhow::{ensure, Context, Result};
use once_cell::sync::OnceCell;
use wasmtime::{
    Config, Engine, Instance, InstancePre, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder,
};

pub(super) enum DiffOutput {
    Eq,
    NotEq {
        width: u32,
        height: u32,
        diff_count: usize,
        diff_image: Vec<u8>,
    },
}

static PRE: OnceCell<InstancePre<StoreLimits>> = OnceCell::new();

fn compile() -> Result<InstancePre<StoreLimits>> {
    let engine = Engine::new(Config::new().consume_fuel(true))?;
    let module = Module::new(&engine, include_bytes!("../../../../../guest/image.wasm"))?;
    let mut linker = Linker::new(&engine);
    // libc links WASI symbols, even for unused paths. Never forward them.
    linker.define_unknown_imports_as_traps(&module)?;
    Ok(linker.instantiate_pre(&module)?)
}

struct Guest {
    store: Store<StoreLimits>,
    instance: Instance,
    memory: Memory,
}

impl Guest {
    fn new(a: &[u8], b: &[u8], fuel: u64) -> Result<Self> {
        let len = u32::try_from(a.len().checked_add(b.len()).context("input overflow")?)?;
        ensure!(len <= 512 << 20, "compressed input exceeds 512 MiB");
        let pre = PRE.get_or_try_init(compile)?;
        let limits = StoreLimitsBuilder::new()
            .memory_size(2 << 30)
            .memories(1)
            .build();
        let mut store = Store::new(pre.module().engine(), limits);
        store.limiter(|state| state);
        store.set_fuel(fuel)?;
        let instance = pre.instantiate(&mut store)?;
        let memory = instance
            .get_memory(&mut store, "memory")
            .context("missing memory")?;
        let ptr = instance
            .get_typed_func::<u32, u32>(&mut store, "allocate")?
            .call(&mut store, len)? as usize;
        memory.write(&mut store, ptr, a)?;
        memory.write(&mut store, ptr + a.len(), b)?;
        Ok(Self {
            store,
            instance,
            memory,
        })
    }
}

pub fn needs_png(bytes: &[u8]) -> Result<bool> {
    let mut g = Guest::new(bytes, &[], 1_000_000_000)?;
    Ok(g.instance
        .get_typed_func::<(), u32>(&mut g.store, "needs_png")?
        .call(&mut g.store, ())?
        != 0)
}

pub(super) fn diff(a: &[u8], b: &[u8], options: &Options<'_>) -> Result<DiffOutput> {
    if a == b {
        return Ok(DiffOutput::Eq);
    }
    let mut g = Guest::new(a, b, 500_000_000_000)?;
    let args = (
        a.len() as u32,
        options.matching_threshold.unwrap_or_default(),
        u32::from(!options.enable_antialias.unwrap_or_default()),
        u32::from(options.diff_image_format == Some(DiffImageFormat::Png)),
    );
    let result = g
        .instance
        .get_typed_func::<(u32, f32, u32, u32), u64>(&mut g.store, "compare")?
        .call(&mut g.store, args)?;
    match result {
        0 => anyhow::bail!("image comparison failed"),
        1 => return Ok(DiffOutput::Eq),
        _ => {}
    }
    let mut header = [0u8; 20];
    g.memory
        .read(&g.store, usize::try_from(result)?, &mut header)?;
    let [width, height, count, ptr, len] =
        std::array::from_fn(|i| u32::from_le_bytes(header[i * 4..i * 4 + 4].try_into().unwrap()));
    ensure!(
        width != 0 && height != 0 && u64::from(count) <= u64::from(width) * u64::from(height),
        "invalid image dimensions"
    );
    ensure!(len > 0 && len <= 256 << 20, "invalid diff size");
    let diff_image = g
        .memory
        .data(&g.store)
        .get(ptr as usize..)
        .and_then(|data| data.get(..len as usize))
        .context("invalid diff buffer")?
        .to_vec();
    Ok(DiffOutput::NotEq {
        width,
        height,
        diff_count: count as usize,
        diff_image,
    })
}

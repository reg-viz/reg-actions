# reg_core

The Rust comparison engine and report template come from reg-cli
`0.19.0-rc0`, commit `a5caf30d8e6ae1d9daf69d5eadf4cb6ccceddaa3`.
The local port exposes image discovery, pair comparison and report generation
so the host can run independent single-threaded WASI instances in parallel.
This copy omits the upstream benchmark and its development dependencies.

The bundled report JavaScript and CSS are the reg-cli-report-ui `v0.5.0`
assets embedded in the previous `reg.wasm` module. Their bytes can be
checked against that module by generating an HTML report with the previous
release and extracting the inline stylesheet and the script after the
`window['__reg__']` assignment. The browser bundle's licence is in
`report/ui/LICENSE`.

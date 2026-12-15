# reg_core

The Rust comparison engine and report template come from reg-cli
`0.19.0-rc0`, commit `a5caf30d8e6ae1d9daf69d5eadf4cb6ccceddaa3`.
The local WASI port replaces Rayon with sequential iteration and writes each
diff immediately. The entire crate is compiled into the embedded guest.
This copy omits the upstream benchmark and its development dependencies.

The bundled report JavaScript and CSS are the reg-cli-report-ui `v0.5.0`
assets embedded in the previous `reg.wasm` module. Their bytes can be
checked against that module by generating an HTML report with the previous
release and extracting the inline stylesheet and the script after the
`window['__reg__']` assignment. The browser bundle's licence is in
`report/ui/LICENSE`.

This is the SSE4.1 lossless decoder translation unit and its headers from
the libwebp submodule at commit `89c5b917463c07bfb5b6390b81d258c49d5fe8c6`
used by image-diff-rs `0.1.1`. That release omits this file from its C
build, while MSVC and Intel macOS enable the corresponding dispatch code.
The former native build used this workaround. The WASM guest does not use SSE4.1.

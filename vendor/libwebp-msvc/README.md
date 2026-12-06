This is the SSE4.1 lossless decoder translation unit and its headers from
the libwebp submodule at commit `89c5b917463c07bfb5b6390b81d258c49d5fe8c6`
used by image-diff-rs `0.1.1`. That release omits this file from its C
build, while MSVC enables the corresponding dispatch code. The root
build script compiles the missing unit for Windows x86-64 MSVC only.

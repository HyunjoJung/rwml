//! Build script configuring N-API symbol linkage for `rwml-native`.

#![deny(unsafe_code)]

fn main() {
    napi_build::setup();
}

//! The syntaxes of the editor (F02, TODO 1.1.2, Q105): the set of two-face with the grammars
//! of `assets/syntaxes/` (PowerShell, Inno Setup) added, linked and written to `OUT_DIR`, so
//! the binary embeds them and nothing is read from the disk at runtime. A grammar whose
//! regular expressions the pure-Rust engine cannot run fails the build here, not the editor.

use std::{env, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=assets/syntaxes");
    println!("cargo:rerun-if-changed=build.rs");
    let mut builder = two_face::syntax::extra_newlines().into_builder();
    builder
        .add_from_folder("assets/syntaxes", true)
        .expect("the grammars of assets/syntaxes load");
    let set = builder.build();
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    syntect::dumps::dump_to_uncompressed_file(&set, out.join("syntaxes.bin"))
        .expect("the syntaxes are written to OUT_DIR");
}

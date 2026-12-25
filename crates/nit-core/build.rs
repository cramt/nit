//! Compiles nit's own grammars: the C that tree-sitter generated from `grammars/*/grammar.js`.

fn main() {
    let po = std::path::Path::new("grammars/po/src");
    println!("cargo:rerun-if-changed={}", po.join("parser.c").display());
    cc::Build::new()
        .include(po)
        .file(po.join("parser.c"))
        .warnings(false)
        .compile("tree-sitter-po");
}

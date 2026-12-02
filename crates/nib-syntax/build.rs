fn main() {
    cc::Build::new()
        .file("vendor/tree-sitter-sql/parser.c")
        .include("vendor/tree-sitter-sql")
        .compile("tree_sitter_sql");
    println!("cargo:rerun-if-changed=vendor/tree-sitter-sql/parser.c");
    println!("cargo:rerun-if-changed=vendor/tree-sitter-sql/tree_sitter/parser.h");
}

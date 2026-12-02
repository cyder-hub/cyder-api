fn main() {
    // embed_migrations! cannot track newly added migration directories itself.
    println!("cargo:rerun-if-changed=migrations/sqlite");
    println!("cargo:rerun-if-changed=migrations/postgres");
}

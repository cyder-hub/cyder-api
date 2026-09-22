fn main() {
    // embed_migrations! cannot track newly added migration directories itself.
    println!("cargo:rerun-if-changed=migrations/sqlite_r102");
    println!("cargo:rerun-if-changed=migrations/postgres_r102");
}

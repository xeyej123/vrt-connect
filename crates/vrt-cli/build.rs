fn main() {
    #[cfg(windows)]
    embed_resource::compile("vrt.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("compile Windows resources");
}

fn main() {
    #[cfg(all(windows, feature = "terminal-preview"))]
    embed_resource::compile_for_examples("preview.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("compile preview icon");
}

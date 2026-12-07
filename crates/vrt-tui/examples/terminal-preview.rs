#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    vrt_tui::preview::run(
        args.iter().any(|arg| arg == "--idle-redraw"),
        args.iter().any(|arg| arg == "--flag-gallery"),
        args.iter().any(|arg| arg == "--full-preview"),
    )
    .await
}

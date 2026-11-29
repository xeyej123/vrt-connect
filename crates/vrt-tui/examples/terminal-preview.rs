#[tokio::main(flavor = "current_thread")]
async fn main() -> std::io::Result<()> {
    let idle_redraw = std::env::args_os().any(|arg| arg == "--idle-redraw");
    vrt_tui::preview::run(idle_redraw).await
}

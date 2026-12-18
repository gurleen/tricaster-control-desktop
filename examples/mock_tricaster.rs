//! Runs a pretend TriCaster: `cargo run --example mock_tricaster -- [port]`.
//! It prints every shortcut it receives. Add `--no-sockets` to make the app
//! fall back to HTTP.

#[path = "../tests/mock/mod.rs"]
mod mock;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let port: u16 = args.iter().find_map(|a| a.parse().ok()).unwrap_or(8090);
    let sockets = !args.iter().any(|a| a == "--no-sockets");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    println!("Pretend TriCaster on http://{}", listener.local_addr()?);
    mock::Mock::new(sockets, None, true).serve(listener).await;
    Ok(())
}

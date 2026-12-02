//! `daihon view`: 台本を 1 枚の HTML に書き出す・127.0.0.1 だけで出す。
//!
//! ページそのもの（雛形と中身）は daihon-core の `page` モジュールが作る。ここは書き出し先と、見るだけの小さな HTTP サーバだけ。
//! - 待ち受けは 127.0.0.1 だけ（LAN には出さない。別の Mac からは ssh の転送ごしに見る）
//! - 開き直すたびに台本を読み直す（起動し直さなくてよい）
//! - GET と HEAD のほかは 405 で断る（承認や記録はターミナルで行う）
//! - Ctrl-C（SIGINT）か SIGTERM ですぐに終わる

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};

/// 既定のポート。
pub const DEFAULT_PORT: u16 = 8787;

/// ページを作る（`since` が `None` なら HEAD と比べる）。
pub fn build(workdir: &Path, since: Option<&str>) -> Result<String> {
    daihon_core::page_from_root(workdir, since).map_err(|e| anyhow!("{e}"))
}

/// `--out` の先に書き出す。
pub fn write_out(workdir: &Path, since: Option<&str>, out: &Path) -> Result<()> {
    let html = build(workdir, since)?;
    std::fs::write(out, html).with_context(|| format!("{} に書けません", out.display()))?;
    Ok(())
}

/// 127.0.0.1:`port` で待ち受けて、ページを出し続ける（Ctrl-C で終わる）。
pub fn serve(workdir: &Path, since: Option<&str>, port: u16) -> Result<()> {
    // 起動の前に一度作って、台本や比べる版の誤りをここで知らせる。
    build(workdir, since)?;
    let listener = TcpListener::bind(("127.0.0.1", port))
        .with_context(|| format!("127.0.0.1:{port} で待ち受けられません（ほかのプロセスが使っていれば --port で変える）"))?;
    install_signal_handlers();
    let url = format!("http://127.0.0.1:{port}/");
    println!("台本のページを出しています: {url}");
    println!("  127.0.0.1 だけで待ち受けています（LAN には出しません）。開き直すたびに台本を読み直します。止めるときは Ctrl-C。");
    println!("  比べる版: {}", since.unwrap_or(daihon_core::DEFAULT_SINCE));
    println!("別の Mac から見るとき: その Mac のターミナルで次を打ち（つないだままにする）、ブラウザで http://localhost:{port}/ を開く");
    println!("  ssh -N -L {port}:127.0.0.1:{port} <ユーザー名>@<この Mac のホスト名か IP>");
    let _ = std::io::stdout().flush();

    let workdir: PathBuf = workdir.to_path_buf();
    let since: Option<String> = since.map(str::to_string);
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let workdir = workdir.clone();
        let since = since.clone();
        std::thread::spawn(move || {
            let _ = handle(stream, &workdir, since.as_deref());
        });
    }
    Ok(())
}

fn handle(mut stream: TcpStream, workdir: &Path, since: Option<&str>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    // 見出しを読み切る（本文は読み捨てる）。
    let mut content_length: u64 = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let t = line.trim_end();
        if t.is_empty() {
            break;
        }
        if let Some((k, v)) = t.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            content_length = v.trim().parse().unwrap_or(0);
        }
    }
    if content_length > 0 {
        let _ = std::io::copy(&mut reader.by_ref().take(content_length.min(1 << 20)), &mut std::io::sink());
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    let path = target.split(['?', '#']).next().unwrap_or("/");

    let (status, ctype, body): (&str, &str, Vec<u8>) = match method {
        "GET" | "HEAD" if path == "/" || path == "/index.html" => match build(workdir, since) {
            Ok(html) => ("200 OK", "text/html; charset=utf-8", html.into_bytes()),
            Err(e) => ("500 Internal Server Error", "text/plain; charset=utf-8", format!("台本を読めません: {e}\n").into_bytes()),
        },
        "GET" | "HEAD" => ("404 Not Found", "text/plain; charset=utf-8", "ありません（ページは / だけです）\n".as_bytes().to_vec()),
        _ => (
            "405 Method Not Allowed",
            "text/plain; charset=utf-8",
            "このページは見るだけです。承認や記録はターミナルで行います（daihon approve / daihon check）。\n".as_bytes().to_vec(),
        ),
    };
    let mut head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        body.len()
    );
    if status.starts_with("405") {
        head.push_str("Allow: GET, HEAD\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    if method != "HEAD" {
        stream.write_all(&body)?;
    }
    stream.flush()?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    Ok(())
}

#[cfg(unix)]
extern "C" fn on_signal(_sig: libc::c_int) {
    // シグナルの中で安全に呼べるものだけを使う。
    let msg = "\n止めました\n".as_bytes();
    unsafe {
        libc::write(1, msg.as_ptr().cast(), msg.len());
        libc::_exit(130);
    }
}

/// Ctrl-C と SIGTERM で終わるようにする。
///
/// 対話のないシェルが `&` で起動したプロセスは SIGINT を無視する設定を受け継ぐので、明示的に受け取る口を付ける。
fn install_signal_handlers() {
    #[cfg(unix)]
    unsafe {
        let handler = on_signal as extern "C" fn(libc::c_int) as libc::sighandler_t;
        libc::signal(libc::SIGINT, handler);
        libc::signal(libc::SIGTERM, handler);
    }
}

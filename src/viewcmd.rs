//! `daihon view`: 台本を 1 枚の HTML に書き出す・127.0.0.1 だけで出す。
//!
//! ページの組み立て、見た時点の記録、合言葉の確かめ、記録（承認・人の確認・作り直しの依頼）の書き込みは、
//! すべて daihon-core（`daihon_core::page`・`daihon_core::viewserve`）が行う。ここは書き出し先と、小さな HTTP の配管だけ。
//! - 待ち受けは 127.0.0.1 だけ（LAN には出さない。別の Mac からは ssh の転送ごしに見る）
//! - 要求 1 つごとに `daihon_core::viewserve::handle_request` に渡す（開き直すたびに台本を読み直す）
//! - Ctrl-C（SIGINT）か SIGTERM ですぐに終わる

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};

/// 既定のポート。
pub const DEFAULT_PORT: u16 = 8787;

fn page_options(since: Option<&str>, visit_gap: Duration) -> daihon_core::PageOptions {
    daihon_core::PageOptions { since: since.map(str::to_string), visit_gap, record_visit: true, token: None }
}

/// ページを作る（記録のボタンなし）。`since` が `None` なら前回ページを見た時点と比べる。見た時点を記録する。
pub fn build(workdir: &Path, since: Option<&str>, visit_gap: Duration) -> Result<String> {
    daihon_core::page::build_page(workdir, &page_options(since, visit_gap)).map_err(|e| anyhow!("{e}"))
}

/// `--out` の先に書き出す。
pub fn write_out(workdir: &Path, since: Option<&str>, visit_gap: Duration, out: &Path) -> Result<()> {
    let html = build(workdir, since, visit_gap)?;
    std::fs::write(out, html).with_context(|| format!("{} に書けません", out.display()))?;
    Ok(())
}

/// 127.0.0.1:`port` で待ち受けて、ページを出し続ける（Ctrl-C で終わる）。
pub fn serve(workdir: &Path, since: Option<&str>, visit_gap: Duration, port: u16) -> Result<()> {
    // 起動の前に台本を一度読んで、台本や比べる版の誤りをここで知らせる（見た時点は記録しない）。
    daihon_core::page::page_from_root(workdir, since).map_err(|e| anyhow!("{e}"))?;
    let listener = TcpListener::bind(("127.0.0.1", port))
        .with_context(|| format!("127.0.0.1:{port} で待ち受けられません（ほかのプロセスが使っていれば --port で変える）"))?;
    install_signal_handlers();
    // 合言葉は起動のたびに daihon-core が作り、ページに埋め込む。記録の送信の確かめも daihon-core が行う。
    let mut opts = daihon_core::viewserve::ServeOptions::new(daihon_core::viewserve::new_page_token());
    opts.since = since.map(str::to_string);
    opts.visit_gap = visit_gap;
    // エージェント（修正ループの開発役など）の目印のある環境で出したページは、記録の送信を断る。
    opts.agent_mark = daihon_core::human_log::agent_mark();

    let url = format!("http://127.0.0.1:{port}/");
    println!("台本のページを出しています: {url}");
    println!("  127.0.0.1 だけで待ち受けています（LAN には出しません）。開き直すたびに台本を読み直します。止めるときは Ctrl-C。");
    match since {
        Some(rev) => println!("  比べる版: {rev}"),
        None => println!("  比べる相手: 前回ページを見た時点（{} 分以上あいたら新しい見た回にする）", visit_gap.as_secs() / 60),
    }
    if let Some(mark) = &opts.agent_mark {
        println!(
            "  開発役（エージェント）の目印（{}={mark}）があるので、記録のボタンの送信は断ります（人の記録は人だけが付けます）",
            daihon_core::human_log::AGENT_MARK_ENV
        );
    }
    println!("  承認・人の確認・判断は、ページのボタンで記録できます（台本の中身は書き換えません）。");
    println!("別の Mac から見るとき: その Mac のターミナルで次を打ち（つないだままにする）、ブラウザで http://localhost:{port}/ を開く");
    println!("  ssh -N -L {port}:127.0.0.1:{port} <ユーザー名>@<この Mac のホスト名か IP>");
    let _ = std::io::stdout().flush();

    let workdir: Arc<PathBuf> = Arc::new(workdir.to_path_buf());
    let opts = Arc::new(opts);
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let workdir = Arc::clone(&workdir);
        let opts = Arc::clone(&opts);
        std::thread::spawn(move || {
            let _ = handle(stream, &workdir, &opts);
        });
    }
    Ok(())
}

/// 要求を読み、daihon-core に答えを作ってもらって返す。
fn handle(mut stream: TcpStream, workdir: &Path, opts: &daihon_core::viewserve::ServeOptions) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let mut req = daihon_core::viewserve::ViewRequest {
        method: parts.next().unwrap_or("").to_string(),
        target: parts.next().unwrap_or("/").to_string(),
        ..Default::default()
    };
    let mut content_length: usize = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let t = line.trim_end();
        if t.is_empty() {
            break;
        }
        if let Some((k, v)) = t.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
            req.headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let limit = daihon_core::viewserve::MAX_BODY + 1;
    let mut body = Vec::new();
    if content_length > 0 {
        reader.by_ref().take(content_length.min(limit) as u64).read_to_end(&mut body)?;
    }
    req.body = body;

    let resp = daihon_core::viewserve::handle_request(workdir, opts, &req);
    stream.write_all(resp.head().as_bytes())?;
    if req.method != "HEAD" {
        stream.write_all(&resp.body)?;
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

use std::time::Instant;

use phantom_vt::Terminal;

fn main() {
    println!("=== Phantom VT Benchmarks ===");

    // 1. 64 MB dense ASCII throughput (active screen / zero cold-LZ4 drag, comparable to vtebench dense_cells)
    let ascii_dense = vec![b'X'; 64 * 1024 * 1024];
    let mut term_dense = Terminal::with_scrollback(120, 40, 256, 0);
    let t0_dense = Instant::now();
    for chunk in ascii_dense.chunks(65536) {
        term_dense.feed(chunk);
    }
    let dt_dense = t0_dense.elapsed().as_secs_f64();
    let mb_s_dense = (ascii_dense.len() as f64 / (1024.0 * 1024.0)) / dt_dense;
    println!(
        "ascii_dense_64mb:   {:8.1} MB/s ({:.3} s)",
        mb_s_dense, dt_dense
    );

    // 2. 64 MB line-oriented ASCII throughput with live LZ4 scrollback compression
    let ascii_line =
        b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ!@#$%^&*()-_=+[]{}\r\n";
    let mut ascii_buf = Vec::with_capacity(64 * 1024 * 1024);
    while ascii_buf.len() < 64 * 1024 * 1024 {
        ascii_buf.extend_from_slice(ascii_line);
    }
    let mut term = Terminal::new(120, 40);
    let t0 = Instant::now();
    for chunk in ascii_buf.chunks(65536) {
        term.feed(chunk);
    }
    let dt = t0.elapsed().as_secs_f64();
    let mb_s = (ascii_buf.len() as f64 / (1024.0 * 1024.0)) / dt;
    println!("ascii_lines_lz4_64m:{:8.1} MB/s ({:.3} s)", mb_s, dt);

    // 2. 16 MB 24-bit truecolor SGR stream
    let sgr_line = b"\x1b[38;2;255;120;60mINFO\x1b[0m \x1b[1;34mphantom::sync\x1b[0m frame=1024 latency=1.2ms\r\n";
    let mut sgr_buf = Vec::with_capacity(16 * 1024 * 1024);
    while sgr_buf.len() < 16 * 1024 * 1024 {
        sgr_buf.extend_from_slice(sgr_line);
    }
    let mut term_sgr = Terminal::new(120, 40);
    let t1 = Instant::now();
    for chunk in sgr_buf.chunks(65536) {
        term_sgr.feed(chunk);
    }
    let dt_sgr = t1.elapsed().as_secs_f64();
    let sgr_mb_s = (sgr_buf.len() as f64 / (1024.0 * 1024.0)) / dt_sgr;
    println!(
        "sgr_truecolor_16mb: {:8.1} MB/s ({:.3} s)",
        sgr_mb_s, dt_sgr
    );

    // 3. 16 MB mixed UTF-8 CJK + emoji stream
    let utf8_line = "2026-12-13 [测试] 跨端终端同步 ⚡ 渲染帧率 120Hz status=OK\r\n".as_bytes();
    let mut utf8_buf = Vec::with_capacity(16 * 1024 * 1024);
    while utf8_buf.len() < 16 * 1024 * 1024 {
        utf8_buf.extend_from_slice(utf8_line);
    }
    let mut term_utf8 = Terminal::new(120, 40);
    let t2 = Instant::now();
    for chunk in utf8_buf.chunks(65536) {
        term_utf8.feed(chunk);
    }
    let dt_utf8 = t2.elapsed().as_secs_f64();
    let utf8_mb_s = (utf8_buf.len() as f64 / (1024.0 * 1024.0)) / dt_utf8;
    println!(
        "utf8_cjk_emoji_16m: {:8.1} MB/s ({:.3} s)",
        utf8_mb_s, dt_utf8
    );

    // 4. 100,000-line scrollback memory with LZ4 cold pages
    let mut term_100k = Terminal::with_scrollback(120, 40, 2048, 120_000);
    for i in 0..100_000u32 {
        let line = if i == 55_555 {
            format!("row {i:06} PHANTOM_REGEX_TARGET_42 compiling module phantom_vt\r\n")
        } else {
            format!("row {i:06} cargo build output status=ok elapsed=0.4ms\r\n")
        };
        term_100k.feed(line.as_bytes());
    }
    let stats = term_100k.memory_stats();
    let resident_mb = stats.total_resident_bytes as f64 / (1024.0 * 1024.0);
    println!(
        "scrollback_100k:    {:8.2} MB total RSS (hot_rows={}, cold_rows={}, lz4_ratio={:.2}x)",
        resident_mb, stats.hot_rows, stats.cold_rows, stats.compression_ratio
    );

    // 5. Regex search across 100,000 lines (hot + LZ4 cold pages)
    let t3 = Instant::now();
    let found = term_100k
        .search("PHANTOM_REGEX_TARGET_\\d+", true, false, 32)
        .unwrap();
    let dt_search_ms = t3.elapsed().as_secs_f64() * 1000.0;
    println!(
        "regex_search_100k:  {:8.2} ms (matches={})",
        dt_search_ms,
        found.len()
    );
}

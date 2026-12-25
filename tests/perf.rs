mod common;

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::time::Instant;

use common::{build_save, map_block, thing_block, TempDir};
use rimsavexray::scan::stream_scan;

const TARGET_BYTES: u64 = 400 * 1024 * 1024;
const TIME_BUDGET_SECS: f64 = 60.0;
const RSS_BUDGET_BYTES: u64 = 500 * 1024 * 1024;

#[cfg(windows)]
fn peak_rss_bytes() -> u64 {
    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(
            process: isize,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }
    unsafe {
        let mut pmc = std::mem::zeroed::<ProcessMemoryCounters>();
        pmc.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            pmc.peak_working_set_size as u64
        } else {
            0
        }
    }
}

#[cfg(unix)]
fn peak_rss_bytes() -> u64 {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            if let Some(kb_str) = rest.split_whitespace().next() {
                if let Ok(kb) = kb_str.parse::<u64>() {
                    return kb * 1024;
                }
            }
        }
    }
    0
}

#[test]
#[ignore = "400 MB synthetic-save scale gate; run with cargo test --release --test perf -- --ignored --nocapture"]
fn scale_400mb_under_60s_under_500mb_rss() {
    let td = TempDir::new("perf400");
    let path = td.path.join("big.rws");
    let names = ["Wall", "Plant_Grass", "Steel", "Filth_Dirt"];
    let batch = 500u32;
    let mut template = String::new();
    for i in 0..batch {
        let name = names[(i as usize) % names.len()];
        template.push_str(&thing_block(name, None, name == "Steel", i));
    }
    let header_full = build_save("", "", "", "", "", "");
    let header = format!(
        "{}<maps>",
        header_full.split("<maps>").next().unwrap_or(&header_full)
    );
    let footer = "</maps></game></savegame>";

    let mut maps = 0usize;
    {
        let mut writer = BufWriter::with_capacity(1 << 20, File::create(&path).unwrap());
        writer.write_all(header.as_bytes()).unwrap();
        let mut written = header.len() as u64;
        while written < TARGET_BYTES {
            let block = map_block(maps, &template, "");
            writer.write_all(block.as_bytes()).unwrap();
            written += block.len() as u64;
            maps += 1;
        }
        writer.write_all(footer.as_bytes()).unwrap();
        writer.flush().unwrap();
    }
    let file_size = fs::metadata(&path).unwrap().len();
    assert!(file_size >= TARGET_BYTES);

    let started = Instant::now();
    let result = stream_scan(&path).unwrap();
    let elapsed = started.elapsed().as_secs_f64();
    let peak = peak_rss_bytes();
    println!(
        "RUST 400MB: size={file_size} things={} time={elapsed:.2}s peak_rss={:.1}MB",
        result.map_things(),
        peak as f64 / (1u64 << 20) as f64
    );

    assert!(elapsed < TIME_BUDGET_SECS, "parse took {elapsed:.2}s");
    if peak > 0 {
        assert!(
            peak < RSS_BUDGET_BYTES,
            "peak RSS {:.1} MB",
            peak as f64 / (1u64 << 20) as f64
        );
    }
    assert_eq!(result.map_things(), batch as u64 * maps as u64);
    assert_eq!(result.sections.values().sum::<u64>(), result.xml_bytes);
    assert_eq!(result.xml_bytes, file_size);
    assert!(result.read_only_ok());
}

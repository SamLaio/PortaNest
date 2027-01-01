#![windows_subsystem = "windows"]
mod catalog;
mod icons;
mod manage;
mod scan;
mod store;
mod ui;
use catalog::Catalog;
use std::{env, io, path::PathBuf, time::Instant};
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE,
};

fn main() {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE);
    }
    let mut args = env::args_os().skip(1);
    let flag = args.next();
    let cache = flag.as_deref() == Some(std::ffi::OsStr::new("--cache-icons"));
    if cache || flag.as_deref() == Some(std::ffi::OsStr::new("--check")) {
        let time = Instant::now();
        let result = args
            .next()
            .map(PathBuf::from)
            .ok_or_else(|| io::Error::other("缺少平台路徑"))
            .and_then(|p| Catalog::read(&p));
        match result {
            Ok(c) if cache => {
                let size = icons::size();
                let stats = icons::load(&c.platform, &c.apps, size, || false, |_, _| true);
                println!(
                    "apps={} size={size} hits={} extracted={} failed={} write={} elapsed_ms={}",
                    c.apps.len(),
                    stats.hits,
                    stats.extracted,
                    stats.failed,
                    stats.write,
                    time.elapsed().as_millis()
                );
            }
            Ok(c) => println!(
                "apps={} hidden={} favorites={} skipped={} elapsed_ms={}",
                c.apps.len(),
                c.apps.iter().filter(|a| a.hidden).count(),
                c.apps.iter().filter(|a| a.favorite).count(),
                c.skipped,
                time.elapsed().as_millis()
            ),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let Err(e) = ui::run() {
        ui::error(&e.to_string());
    }
}

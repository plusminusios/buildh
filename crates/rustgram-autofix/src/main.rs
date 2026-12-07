//! CLI AutoFix: `rustgram-autofix [--root DIR] [--fix]`.
//!
//! Без `--fix` — только диагностика (код 1, если есть находки).
//! С `--fix` — безопасный ремонт с бэкапами (код 1, если остались вопросы).

use rustgram_autofix::AutoFix;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut root = std::env::current_dir().unwrap_or_else(|_| ".".into());
    let mut fix_mode = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--fix" => fix_mode = true,
            "--check" => fix_mode = false,
            "--root" => {
                index += 1;
                if let Some(path) = args.get(index) {
                    root = path.into();
                }
            }
            other => {
                eprintln!(
                    "неизвестный аргумент: {other}\nиспользование: rustgram-autofix [--root DIR] [--fix|--check]"
                );
                std::process::exit(2);
            }
        }
        index += 1;
    }

    let report = AutoFix::new(&root, fix_mode).run();
    println!("{}", report.to_markdown());
    let code = report.exit_code();
    if code != 0 {
        eprintln!(
            "AutoFix: есть находки, требующие внимания ({} шт.)",
            report.needs_attention().len()
        );
    }
    std::process::exit(code);
}

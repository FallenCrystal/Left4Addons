use super::cmdline::{parse_command_line, resolve_spawn_program};
use std::path::{Path, PathBuf};

#[test]
fn parse_command_line_handles_windows_paths_quotes_and_rejects_invalid_input() {
    let (prog, args) = parse_command_line(
        r#"C:\Users\Alice\Left4Filters\.venv\Scripts\python.exe "D:\My Models\Left4Filters\deploy\l4filter.py" --stdio --vision-provider cuda"#,
    )
    .unwrap();
    assert_eq!(
        prog,
        r"C:\Users\Alice\Left4Filters\.venv\Scripts\python.exe"
    );
    assert_eq!(
        args,
        vec![
            r"D:\My Models\Left4Filters\deploy\l4filter.py",
            "--stdio",
            "--vision-provider",
            "cuda"
        ]
    );

    let (prog2, args2) =
        parse_command_line(r#"'/opt/my filters/python' --model-dir "C:\dir\\" --threads 4"#)
            .unwrap();
    assert_eq!(prog2, "/opt/my filters/python");
    assert_eq!(args2, vec!["--model-dir", r"C:\dir\", "--threads", "4"]);

    let (prog3, args3) = parse_command_line(r#"python -c "print(\"hi\")""#).unwrap();
    assert_eq!(prog3, "python");
    assert_eq!(args3, vec!["-c", r#"print("hi")"#]);

    assert!(parse_command_line("").is_err());
    assert!(parse_command_line("   ").is_err());
    assert!(parse_command_line("python --stdio\nrm -rf /").is_err());
    assert!(parse_command_line(r#"python "unclosed"#).is_err());
    assert!(parse_command_line("python 'unclosed").is_err());
}

#[test]
fn resolve_spawn_program_joins_relative_paths_with_cwd_and_leaves_bare_names_alone() {
    let cwd = Path::new("/opt/Left4Filters/deploy");
    assert_eq!(
        resolve_spawn_program("python", Some(cwd)),
        PathBuf::from("python")
    );
    assert_eq!(
        resolve_spawn_program("../.venv/bin/python", Some(cwd)),
        PathBuf::from("/opt/Left4Filters/deploy/../.venv/bin/python")
    );
    assert_eq!(
        resolve_spawn_program(r"..\.venv\Scripts\python.exe", Some(cwd)),
        cwd.join(r"..\.venv\Scripts\python.exe")
    );
    assert_eq!(
        resolve_spawn_program("/usr/bin/python3", Some(cwd)),
        PathBuf::from("/usr/bin/python3")
    );
    assert_eq!(
        resolve_spawn_program("./worker.sh", None),
        PathBuf::from("./worker.sh")
    );
}

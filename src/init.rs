use std::fs;
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::process::Command;

pub fn run() -> io::Result<()> {
    let cwd = std::env::current_dir()?;
    println!("Initializing a new Nido project in {}", cwd.display());

    let name = prompt("API name: ")?;
    let name = name.trim();
    if name.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "API name cannot be empty",
        ));
    }

    let project_dir = cwd.join(name);
    if project_dir.exists() {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} already exists", project_dir.display()),
        ));
    }
    fs::create_dir_all(&project_dir)?;
    println!("Created {}", project_dir.display());

    write_compose(&project_dir, name)?;
    println!("Wrote {}", project_dir.join("compose.yaml").display());

    maybe_git_init(&project_dir)?;
    check_docker();

    println!();
    println!("Next steps:");
    println!("  cd {name}");
    println!("  nido serve --start");
    Ok(())
}

fn write_compose(dir: &Path, name: &str) -> io::Result<()> {
    let contents = format!(
        "services:\n  \
         postgres:\n    \
         image: postgres:17-alpine\n    \
         environment:\n      \
         POSTGRES_USER: {name}\n      \
         POSTGRES_PASSWORD: {name}\n      \
         POSTGRES_DB: {name}\n    \
         ports:\n      \
         - \"5432:5432\"\n    \
         volumes:\n      \
         - postgres_data:/var/lib/postgresql/data\n\
         volumes:\n  \
         postgres_data:\n"
    );
    fs::write(dir.join("compose.yaml"), contents)
}

fn maybe_git_init(dir: &Path) -> io::Result<()> {
    if !command_exists("git") {
        println!("git not found on PATH; skipping repo init");
        return Ok(());
    }
    let answer = prompt("Initialize a git repository in the new project? [Y/n]: ")?;
    let answer = answer.trim().to_lowercase();
    if !answer.is_empty() && answer != "y" && answer != "yes" {
        return Ok(());
    }
    let status = Command::new("git")
        .arg("init")
        .arg("--quiet")
        .current_dir(dir)
        .status()?;
    if status.success() {
        println!("Initialized git repository");
    } else {
        eprintln!("git init failed with status {status}");
    }
    Ok(())
}

fn check_docker() {
    if command_exists("docker") {
        println!("docker found");
    } else {
        println!("docker not found on PATH — install Docker to run `nido serve --start`");
    }
}

fn command_exists(cmd: &str) -> bool {
    Command::new(cmd)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn prompt(message: &str) -> io::Result<String> {
    print!("{message}");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(line)
}

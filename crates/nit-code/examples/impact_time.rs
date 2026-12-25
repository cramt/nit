//! Times `impact` the way an agent's first call meets it: the index ready (the daemon opens it
//! with the review), then `impact` cold, then the same question warm.
//!
//! On a checkout:  `cargo run --profile local -p nit-code --example impact_time -- <checkout> [base]`
//! On a generated repository of `files` TypeScript files (a regression check that needs no
//! other repository): `… --example impact_time -- --generate <empty dir> [files]`
//!
//! With `NIT_IMPACT_KEPT=<file>`, parsed files are kept on disk as the daemon keeps them, so a
//! second run is a second cold start. The answer is printed on stdout, the times on stderr.

use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

use anyhow::{bail, Context};

fn main() -> anyhow::Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(run())
}

async fn run() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (root, base) = match args.as_slice() {
        [flag, dir, rest @ ..] if flag == "--generate" => {
            let files = rest.first().map_or(Ok(3000), |n| n.parse())?;
            generate(Path::new(dir), files)?;
            (Path::new(dir).to_path_buf(), "base".to_owned())
        }
        [root, rest @ ..] => (
            Path::new(root).to_path_buf(),
            rest.first()
                .cloned()
                .unwrap_or_else(|| "origin/main".into()),
        ),
        [] => bail!("usage: impact_time <checkout> [base] | --generate <dir> [files]"),
    };
    let merge_base = git(&root, &["merge-base", &base, "HEAD"])?
        .trim()
        .to_owned();
    let patch = git(&root, &["diff", "--no-color", "--no-ext-diff", &merge_base])?;
    if let Some(store) = std::env::var_os("NIT_IMPACT_KEPT") {
        nit_code::kept::keep(Path::new(&store), "impact_time");
    }
    let started = Instant::now();
    let nav = nit_code::navigate::Navigator::open(&root, &merge_base).await?;
    let _ = nav.references("nit_impact_time_none", "").await;
    let ready = started.elapsed();
    let cold = Instant::now();
    let first = nav.impact(&patch).await;
    let cold = cold.elapsed();
    let warm = Instant::now();
    let again = nav.impact(&patch).await;
    let warm = warm.elapsed();
    if first != again {
        bail!("a second impact answered otherwise");
    }
    eprintln!("index ready {ready:?}, cold impact {cold:?}, warm {warm:?}");
    println!("{}", serde_json::to_string_pretty(&first)?);
    Ok(())
}

fn git(root: &Path, args: &[&str]) -> anyhow::Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .context("git")?;
    if !out.status.success() {
        bail!("git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A repository of `files` TypeScript files as a large app is: every file imports a shared
/// `run`, declares its own `loader` and `handle`, and many call the changed `postReceipt`, whose
/// throw and return the change alters. Committed as `base`, then changed on `HEAD`.
fn generate(dir: &Path, files: usize) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir.join("src/routes"))?;
    let lib = |status: u32, body: &str| {
        format!(
            "export function run(job) {{\n  return job.go();\n}}\n\nexport function postReceipt(id) {{\n  if (!id) {{\n    throw new Response({body}, {{\n      status: {status},\n    }});\n  }}\n  return {{ id, posted: true }};\n}}\n"
        )
    };
    std::fs::write(dir.join("src/lib.ts"), lib(400, "\"Missing id\""))?;
    for i in 0..files {
        let mut text = String::from("import { run, postReceipt } from \"../lib\";\n\n");
        let _ = writeln!(text, "export async function loader(req) {{\n  const job = await run(req);\n  // run the job, then post it\n  return job;\n}}\n");
        if i % 3 == 0 {
            let _ = writeln!(text, "export function handle{i}(id) {{\n  const r = postReceipt(id);\n  if (r.status === 400) return null;\n  return r;\n}}\n");
        }
        // Long files, as an app's are: the parse is what a cold answer pays for.
        for j in 0..60 {
            let _ = writeln!(
                text,
                "export function step{j}(input, options = {{}}) {{\n  const result = run({{ input, step: {j}, ...options }});\n  if (result.failed) {{\n    return {{ ok: false, reason: `step {j} failed` }};\n  }}\n  return {{ ok: true, value: result.value }};\n}}\n"
            );
        }
        for j in 0..20 {
            let _ = writeln!(
                text,
                "const value{j} = {{ name: \"item {i}-{j}\", run: () => {j} }};"
            );
        }
        std::fs::write(dir.join(format!("src/routes/r{i}.ts")), text)?;
    }
    std::fs::write(dir.join("src/spec.ts"), "export const responses = {\n  \"400\": {\n    description: \"Missing id\",\n    content: text\n  },\n};\n")?;
    git(dir, &["init", "-q", "-b", "main"])?;
    git(
        dir,
        &[
            "-c",
            "user.name=nit",
            "-c",
            "user.email=nit@localhost",
            "add",
            ".",
        ],
    )?;
    git(
        dir,
        &[
            "-c",
            "user.name=nit",
            "-c",
            "user.email=nit@localhost",
            "commit",
            "-qm",
            "base",
        ],
    )?;
    git(dir, &["branch", "base"])?;
    std::fs::write(
        dir.join("src/lib.ts"),
        lib(400, "JSON.stringify({ error: \"Missing id\" })"),
    )?;
    git(
        dir,
        &[
            "-c",
            "user.name=nit",
            "-c",
            "user.email=nit@localhost",
            "commit",
            "-qam",
            "json body",
        ],
    )?;
    Ok(())
}

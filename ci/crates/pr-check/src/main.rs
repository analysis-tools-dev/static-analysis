//! PR contribution checker for analysis-tools-dev/static-analysis.
//!
//! Reads new YAML files under `data/tools/` selected by the workflow and introduced
//! by a pull request, fetches metadata from the GitHub API for each tool's
//! source repository, and evaluates each tool against the contributing
//! criteria:
//!
//! - At least 20 stars
//! - More than one contributor
//! - Repository is at least 6 months old
//!
//! Writes the report to `COMMENT_OUTPUT_FILE`, or stdout when unset. The
//! `pr-check` workflow publishes the report and closes verified rejections.
//! Tools without a source URL get an RDAP homepage-domain age check for manual
//! review. This checker only reads metadata; it never modifies PRs.
//!
//! Exit code 2 indicates a verified repository criteria failure warranting
//! closure; exit code 1 indicates an error or a check requiring manual review.
//!
//! Expected environment variables:
//!   `GITHUB_TOKEN`        - a token for reading public repository metadata
//!   `COMMENT_OUTPUT_FILE` - (optional) report output path; defaults to stdout

mod checks;
mod criteria;
mod input;
mod network;
mod report;

use anyhow::{Context, Result};
use clap::Parser;
use futures_util::{StreamExt, TryStreamExt, stream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::{env, fs};

use input::{KnownTags, ToolEntry, ToolPath};
use network::{GithubClient, check_tool};
use report::{Comment, Reports};

#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    /// Tag catalog relative to the working directory (or an absolute path).
    #[arg(long, default_value = "data/tags.yml", value_name = "PATH")]
    tags: PathBuf,

    /// New files selected by the caller; only YAML files under data/tools are inspected.
    #[arg(value_name = "FILE")]
    files: Vec<PathBuf>,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<ExitCode> {
    let args = match Args::try_parse() {
        Ok(args) => args,
        Err(error) => {
            // Exit code 2 tells the workflow to close the PR, so CLI errors must use 1.
            let code = if error.use_stderr() {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            };
            error.print()?;
            return Ok(code);
        }
    };
    let token = env::var("GITHUB_TOKEN").context("GITHUB_TOKEN not set")?;

    let client = GithubClient::new(token)?;

    let paths = args
        .files
        .into_iter()
        .filter_map(|path| ToolPath::try_from(path).ok());
    let tools: Vec<_> = paths
        .map(|path| ToolEntry::read(&path))
        .collect::<Result<_>>()?;
    let known_tags = if tools.is_empty() {
        None
    } else {
        Some(KnownTags::read(&args.tags)?)
    };
    let reports: Reports = stream::iter(tools)
        .then(async |tool| {
            let tags = known_tags.as_ref().context("Tag catalog not loaded")?;
            eprintln!("Checking '{}'...", tool.name);
            check_tool(&client, &tool, tags).await
        })
        .try_collect()
        .await?;

    let comment = Comment::from(&reports);

    if let Some(output_file) = env::var("COMMENT_OUTPUT_FILE")
        .ok()
        .filter(|s| !s.is_empty())
    {
        if let Some(parent) = Path::new(&output_file).parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create directory for {output_file}"))?;
        }
        fs::write(&output_file, comment.to_string())
            .with_context(|| format!("Failed to write comment to {output_file}"))?;
        eprintln!("Comment written to {output_file}");
    } else {
        println!("{comment}");
    }

    let exit_code = reports.exit_code();
    if exit_code != ExitCode::SUCCESS {
        eprintln!(
            "One or more tools failed or require manual review of the contributing criteria."
        );
    }

    Ok(exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_files_and_provides_help() -> Result<()> {
        let args = Args::try_parse_from(["pr-check", "data/tools/example.yml", "README.md"])?;
        assert_eq!(
            args.files,
            [
                PathBuf::from("data/tools/example.yml"),
                PathBuf::from("README.md")
            ]
        );
        assert_eq!(args.tags, PathBuf::from("data/tags.yml"));
        let custom =
            Args::try_parse_from(["pr-check", "--tags", "/tmp/tags.yml", "data/tools/new.yml"])?;
        assert_eq!(custom.tags, PathBuf::from("/tmp/tags.yml"));
        assert_eq!(custom.files, [PathBuf::from("data/tools/new.yml")]);
        assert!(Args::try_parse_from(["pr-check"])?.files.is_empty());
        for (flag, kind) in [
            ("--help", clap::error::ErrorKind::DisplayHelp),
            ("--version", clap::error::ErrorKind::DisplayVersion),
            ("--unknown", clap::error::ErrorKind::UnknownArgument),
        ] {
            let error = Args::try_parse_from(["pr-check", flag])
                .err()
                .context("Expected help or error")?;
            assert_eq!(error.kind(), kind);
        }
        Ok(())
    }
}

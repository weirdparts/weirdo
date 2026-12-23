use clap::{Args, Subcommand};
use std::path::PathBuf;

#[derive(Subcommand)]
pub enum Command {
    /// Add libraries to the selected runtime's manifest and refresh its lock.
    Add(Box<Add>),
    /// Remove libraries from the selected runtime's manifest and refresh its lock.
    Remove(Remove),
    /// Install the pinned project tools and fetch dependencies; never connects to hardware.
    Sync(Network),
    /// Refresh Cargo.lock or weird.lock; --upgrade requests newer versions.
    Lock(Lock),
    /// Show the selected application's locked dependency graph.
    Tree(Tree),
}

#[derive(Args, Default)]
pub struct Network {
    /// Fail if declarations and the dependency lock disagree.
    #[arg(long)]
    pub locked: bool,
    /// Use only locally cached sources, without network access.
    #[arg(long)]
    pub offline: bool,
}

#[derive(Args)]
pub struct Selection {
    /// Workspace member to manage; defaults to the configured manifest's package.
    #[arg(short, long)]
    pub package: Option<String>,
    #[command(flatten)]
    pub network: Network,
}

#[derive(Args)]
pub struct Section {
    #[arg(long, conflicts_with = "build")]
    pub dev: bool,
    #[arg(long)]
    pub build: bool,
    /// Cargo target triple or cfg expression for this dependency declaration.
    #[arg(long)]
    pub target: Option<String>,
}

#[derive(Args)]
pub struct Add {
    /// Library names, optionally followed by @version.
    #[arg(required_unless_present_any = ["path", "git"])]
    pub dependencies: Vec<String>,
    /// Local library, relative to the shell's current directory.
    #[arg(long, conflicts_with_all = ["git", "registry"])]
    pub path: Option<PathBuf>,
    /// Foreign source URL: MicroPython metadata/source or an Arduino ZIP/GitHub repository.
    #[arg(long, conflicts_with_all = ["path", "git", "registry"])]
    pub url: Option<String>,
    #[arg(long, conflicts_with = "registry")]
    pub git: Option<String>,
    #[arg(long, requires = "git", conflicts_with_all = ["tag", "rev"])]
    pub branch: Option<String>,
    #[arg(long, requires = "git", conflicts_with = "rev")]
    pub tag: Option<String>,
    #[arg(long, requires = "git")]
    pub rev: Option<String>,
    #[arg(long)]
    pub registry: Option<String>,
    #[arg(long)]
    pub rename: Option<String>,
    #[arg(short = 'F', long)]
    pub features: Vec<String>,
    #[arg(long, conflicts_with = "default_features")]
    pub no_default_features: bool,
    #[arg(long)]
    pub default_features: bool,
    #[arg(long, conflicts_with = "no_optional")]
    pub optional: bool,
    #[arg(long)]
    pub no_optional: bool,
    #[command(flatten)]
    pub section: Section,
    #[command(flatten)]
    pub selection: Selection,
}

#[derive(Args)]
pub struct Remove {
    /// Library names as declared in the selected manifest.
    #[arg(required = true)]
    pub dependencies: Vec<String>,
    #[command(flatten)]
    pub section: Section,
    #[command(flatten)]
    pub selection: Selection,
}

#[derive(Args)]
pub struct Lock {
    /// Update all dependencies, or only the specified packages, within manifest requirements.
    #[arg(long, conflicts_with = "locked")]
    pub upgrade: bool,
    /// Dependency package specs to upgrade; omitted means the entire workspace.
    #[arg(requires = "upgrade")]
    pub dependencies: Vec<String>,
    /// Pin one upgraded dependency to a version or Git revision.
    #[arg(long, requires = "dependencies")]
    pub precise: Option<String>,
    #[command(flatten)]
    pub selection: Selection,
}

#[derive(Args)]
pub struct Tree {
    /// Additional application features, on top of the selected environment's features.
    #[arg(short = 'F', long)]
    pub features: Vec<String>,
    /// Explain which dependencies require this package.
    #[arg(short, long)]
    pub invert: Option<String>,
    #[arg(short, long, default_value = "normal,build")]
    pub edges: String,
    #[arg(long)]
    pub depth: Option<usize>,
    #[arg(long, default_value = "indent", value_parser = ["indent", "depth", "none"])]
    pub prefix: String,
    #[command(flatten)]
    pub selection: Selection,
}

impl Command {
    pub fn selection(&self) -> &Selection {
        match self {
            Self::Add(o) => &o.selection,
            Self::Remove(o) => &o.selection,
            Self::Sync(_) => unreachable!("sync has no package selection"),
            Self::Lock(o) => &o.selection,
            Self::Tree(o) => &o.selection,
        }
    }
}

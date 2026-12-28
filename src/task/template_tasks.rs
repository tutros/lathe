//! What `sbxm template` asks of the tasks (issue 539): the template side never names
//! `crate::task`, so the commands hand it [`TemplateTasks`], which reads the task records and a
//! repo's `lathe.toml`.

use std::path::Path;

use anyhow::{Result, bail};

use super::{config, record};
use crate::template::{self, User, Warm};

/// The tasks under a base folder, as the template side sees them.
pub struct TemplateTasks;

impl template::Tasks for TemplateTasks {
    fn users(&self, base_dir: &Path, tag: &str) -> Result<Vec<User>> {
        let mut users = Vec::new();
        for task in record::load_all(base_dir)? {
            let agents = [&task.worker, &task.reviewer];
            if agents
                .iter()
                .any(|a| a.as_ref().and_then(|a| a.template.as_deref()) == Some(tag))
            {
                users.push(User::Task {
                    id: task.id,
                    kind: task.kind,
                    number: task.number,
                });
            }
        }
        Ok(users)
    }

    /// Also refuses a repo with neither a `[warm]` table nor a `Cargo.toml`, which sbxm's side
    /// would refuse next, naming the file lathe no longer reads (issue 4). The side asks only for a
    /// repo it is about to warm a template with, so nothing else is refused by this.
    fn warm(&self, repo: &Path) -> Result<Option<Warm>> {
        let warm = config::load_warm(repo)?;
        if warm.is_none() && !repo.join("Cargo.toml").is_file() {
            bail!(
                "repo {} has neither a Cargo.toml nor a [warm] table in its {}; add [warm] with \
                 the commands that fill its caches",
                repo.display(),
                config::FILE_NAME
            );
        }
        Ok(warm)
    }
}

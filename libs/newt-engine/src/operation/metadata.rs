use super::*;
use crate::vfs::walk::{self, Control, Entry, Failed, Resume, Visitor};

const MOUNT_POINT_HINT: &str =
    "To change its contents too, tick \"Descend into mount points\" in the Properties dialog.";

/// Every entry under `root`, root first, as `(path, is_dir)`; a root
/// that is a file or a link is the one entry. Without
/// `cross_mount_points` a mount point under the root is left out whole,
/// its own entry included, and the walk says so.
pub(super) async fn collect_chmod_entries(
    vfs: &dyn Vfs,
    root: &Path,
    cross_mount_points: bool,
    reporter: &mut ProgressReporter,
    cancel: &CancellationToken,
) -> Result<Vec<(PathBuf, bool)>, newt_common::Error> {
    let mut collector = AttributeCollector {
        vfs,
        reporter,
        cancel,
        cross_mount_points,
        entries: Vec::new(),
    };
    cancellable(
        cancel,
        walk::walk(
            vfs,
            std::slice::from_ref(&root.to_owned()),
            &walk::WalkOptions::default(),
            &mut collector,
        ),
    )
    .await?;
    Ok(collector.entries)
}

struct AttributeCollector<'a> {
    vfs: &'a dyn Vfs,
    reporter: &'a mut ProgressReporter,
    cancel: &'a CancellationToken,
    cross_mount_points: bool,
    entries: Vec<(PathBuf, bool)>,
}

#[async_trait::async_trait]
impl Visitor for AttributeCollector<'_> {
    async fn entry(&mut self, entry: Entry<'_>) -> Result<Control, newt_common::Error> {
        if self.cancel.is_cancelled() {
            return Err(newt_common::Error::cancelled());
        }
        let is_dir = entry.file.is_dir && !entry.file.is_symlink();
        if is_dir && entry.mount_point && !self.cross_mount_points && entry.depth > 0 {
            skip_mount_point(self.reporter, self.vfs, entry.path, MOUNT_POINT_HINT).await?;
            return Ok(Control::Skip);
        }
        self.entries.push((entry.path.to_owned(), is_dir));
        Ok(Control::Descend)
    }

    async fn failed(
        &mut self,
        what: Failed<'_>,
        error: newt_common::Error,
    ) -> Result<Resume, newt_common::Error> {
        resume_after(self.reporter, self.vfs, what, error, self.cancel).await
    }
}

pub(super) async fn execute_change_properties(
    reporter: &mut ProgressReporter,
    context: &OperationContext,
    mut paths: Vec<VfsPath>,
    change: crate::vfs::PropertyChange,
    recursive: bool,
    cross_mount_points: bool,
    cancel: CancellationToken,
) -> Result<(), newt_common::Error> {
    debug!(
        "execute_change_properties: {} paths, {:?}, recursive={}",
        paths.len(),
        change,
        recursive
    );

    if change.is_empty() {
        return Ok(());
    }

    // Follow redirect_target so a change made in a SearchVfs hits the real
    // files.
    for p in paths.iter_mut() {
        *p = context.registry.dereference(p).await;
    }

    let mut all_entries: Vec<(Arc<dyn Vfs>, PathBuf, String)> = Vec::new();

    for vfs_path in &paths {
        if cancel.is_cancelled() {
            return Err(newt_common::Error::cancelled());
        }

        let (vfs, local_path) = context.registry.resolve(vfs_path)?;

        if recursive {
            // On VFSes that can't stat directories (S3), listed "directories"
            // are synthetic prefixes, not objects — nothing to change.
            let include_dirs = vfs.descriptor().can_stat_directories();
            let entries =
                collect_chmod_entries(&*vfs, &local_path, cross_mount_points, reporter, &cancel)
                    .await?;
            for (entry, entry_is_dir) in entries {
                if entry_is_dir && !include_dirs {
                    continue;
                }
                let display = shown(&*vfs, &entry);
                all_entries.push((vfs.clone(), entry, display));
            }
            continue;
        }

        let display = shown(&*vfs, &local_path);
        all_entries.push((vfs, local_path, display));
    }

    let total_items = all_entries.len() as u64;
    reporter.send_prepared(0, total_items);

    let mut items_done = 0u64;

    for (vfs, local_path, display) in &all_entries {
        // Only between files: a change dropped partway could leave one with
        // its new owner and old mode, or an S3 object without its ACL.
        if cancel.is_cancelled() {
            return Err(newt_common::Error::cancelled());
        }

        reporter.maybe_send_progress(0, items_done, display);

        while let Err(e) = vfs.apply_properties(local_path, &change).await {
            match reporter
                .handle_io_error(
                    e,
                    &format!("Error changing properties of {}", display),
                    None,
                    &cancel,
                    true,
                )
                .await?
            {
                IssueOutcome::Skip => break,
                IssueOutcome::Retry => {}
            }
        }

        items_done += 1;
    }

    reporter.maybe_send_progress(0, items_done, "");
    Ok(())
}

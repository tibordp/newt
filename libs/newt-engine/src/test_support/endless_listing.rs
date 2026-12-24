use crate::filesystem::{Filesystem, ListFilesOptions};
use crate::vfs::FileList;
use newt_common::Error;
use newt_common::path::{VfsId, VfsPath};

/// `Filesystem` stub whose streaming listing never terminates: it pumps
/// empty batches from a blocking task until the receiver is dropped.
/// Exercises cancellation paths — `started`/`stopped` let the test
/// synchronize on the producer's lifecycle.
pub struct EndlessListing {
    pub started: parking_lot::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    pub stopped: parking_lot::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
}

#[async_trait::async_trait]
impl Filesystem for EndlessListing {
    async fn poll_changes(&self, _path: VfsPath) -> Result<(), Error> {
        Ok(())
    }

    async fn list_files(
        &self,
        path: VfsPath,
        _options: ListFilesOptions,
        batch_tx: Option<tokio::sync::mpsc::Sender<FileList>>,
    ) -> Result<FileList, Error> {
        let tx = batch_tx.expect("streaming listing must provide a sender");
        let stopped = self.stopped.lock().take();
        tokio::task::spawn_blocking(move || {
            loop {
                if tx
                    .blocking_send(FileList::new(path.clone(), Vec::new(), None))
                    .is_err()
                {
                    if let Some(stopped) = stopped {
                        let _ = stopped.send(());
                    }
                    return;
                }
            }
        });
        if let Some(started) = self.started.lock().take() {
            let _ = started.send(());
        }
        std::future::pending().await
    }

    async fn touch(&self, _path: VfsPath) -> Result<(), Error> {
        Ok(())
    }

    async fn create_directory(&self, _path: VfsPath) -> Result<(), Error> {
        Ok(())
    }

    async fn fs_stats(&self, _path: VfsPath) -> Result<Option<crate::vfs::FsStats>, Error> {
        Ok(None)
    }

    async fn roots(
        &self,
        _vfs_id: newt_common::path::VfsId,
    ) -> Result<Vec<crate::vfs::RootInfo>, Error> {
        Err(Error::not_supported())
    }

    async fn revalidate(&self, _vfs_id: VfsId) -> Result<crate::vfs::RevalidationOutcome, Error> {
        Ok(crate::vfs::RevalidationOutcome::Fresh)
    }

    async fn file_info(&self, _path: VfsPath, _follow: bool) -> Result<crate::vfs::File, Error> {
        Err(Error::not_supported())
    }

    async fn resolve_link(&self, _path: VfsPath) -> Result<VfsPath, Error> {
        Err(Error::not_supported())
    }

    async fn fold_property_sheets(
        &self,
        _vfs_id: VfsId,
        _paths: Vec<newt_common::path::PathBuf>,
    ) -> Result<crate::vfs::properties::PropertySheet, Error> {
        Err(Error::not_supported())
    }

    async fn read_range(
        &self,
        _path: VfsPath,
        _offset: u64,
        _length: u64,
    ) -> Result<crate::vfs::FileChunk, Error> {
        Err(Error::not_supported())
    }

    async fn open_read_at(
        &self,
        _path: VfsPath,
    ) -> Result<Box<dyn crate::vfs::VfsRandomReader>, Error> {
        Err(Error::not_supported())
    }

    async fn read_file(&self, _path: VfsPath, _max_size: u64) -> Result<Vec<u8>, Error> {
        Err(Error::not_supported())
    }

    async fn write_file(&self, _path: VfsPath, _data: Vec<u8>) -> Result<crate::vfs::File, Error> {
        Err(Error::not_supported())
    }

    async fn find_in_file(
        &self,
        _path: VfsPath,
        _offset: u64,
        _pattern: crate::find::SearchPattern,
        _max_length: u64,
    ) -> Result<Option<crate::find::SearchMatch>, Error> {
        Err(Error::not_supported())
    }
}

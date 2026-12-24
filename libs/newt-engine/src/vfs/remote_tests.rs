use std::sync::Arc;
use std::time::Duration;

use tokio::io::AsyncReadExt;

use super::*;
use crate::api::VfsDispatcher;
use crate::test_support::mock_vfs::{FailureSpec, MockVfs};
use crate::vfs::attributes::WriteOptions;

/// A `RemoteVfs` driving `vfs` across a connection.
fn connect(vfs: Arc<dyn Vfs>) -> RemoteVfs {
    let (client_stream, server_stream) = tokio::io::duplex(64 * 1024);
    // The serving side lives as long as its connection.
    let _ = Communicator::with_dispatcher(server_stream, |outbox| {
        VfsDispatcher::new(vfs, outbox.clone())
    });
    RemoteVfs::new(Communicator::new(client_stream), NativeFs::this_machine())
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

#[tokio::test]
async fn reads_a_file_longer_than_the_window() {
    let content = pattern(40 * newt_rpc::CHUNK_SIZE + 17);
    let remote = connect(MockVfs::builder().file("/f", &content).build());

    let mut reader = remote
        .open_read_async(&PathBuf::from_wire_str("/f"))
        .await
        .unwrap();
    let mut out = Vec::new();
    reader.read_to_end(&mut out).await.unwrap();
    assert_eq!(out, content);
}

#[tokio::test]
async fn an_open_error_comes_from_the_open() {
    let vfs = MockVfs::builder()
        .file("/f", b"content")
        .failure(FailureSpec {
            path: PathBuf::from_wire_str("/f"),
            operation: "open_read_async",
            error: Error::custom("simulated open failure"),
            remaining: None,
        })
        .build();
    let remote = connect(vfs);

    let Err(e) = remote.open_read_async(&PathBuf::from_wire_str("/f")).await else {
        panic!("the open succeeded");
    };
    assert!(e.message.contains("simulated open failure"), "{e}");
}

#[tokio::test]
async fn writes_and_commits_a_file_longer_than_the_window() {
    let content = pattern(40 * newt_rpc::CHUNK_SIZE + 17);
    let vfs = MockVfs::builder().build();
    let remote = connect(vfs.clone());

    let mut writer = remote
        .overwrite_async(&PathBuf::from_wire_str("/f"), &WriteOptions::default())
        .await
        .unwrap();
    let mut offset = 0;
    while offset < content.len() {
        offset += writer.write(&content[offset..]).await.unwrap();
    }
    writer.finish().await.unwrap();

    assert_eq!(vfs.read_content("/f"), content);
}

#[tokio::test]
async fn a_commit_error_comes_from_finish() {
    let vfs = MockVfs::builder()
        .failure(FailureSpec {
            path: PathBuf::from_wire_str("/f"),
            operation: "finish",
            error: Error::custom("simulated commit failure"),
            remaining: None,
        })
        .build();
    let remote = connect(vfs);

    let mut writer = remote
        .overwrite_async(&PathBuf::from_wire_str("/f"), &WriteOptions::default())
        .await
        .unwrap();
    writer.write(b"data").await.unwrap();
    let e = writer.finish().await.unwrap_err();
    assert!(e.message.contains("simulated commit failure"), "{e}");
}

#[tokio::test]
async fn dropping_the_writer_leaves_the_file_uncommitted() {
    let vfs = MockVfs::builder().build();
    let remote = connect(vfs.clone());
    let options = WriteOptions {
        create_new: true,
        ..Default::default()
    };

    // The exclusive open creates the file; only a commit keeps it.
    let mut writer = remote
        .overwrite_async(&PathBuf::from_wire_str("/f"), &options)
        .await
        .unwrap();
    writer.write(b"partial").await.unwrap();
    assert!(vfs.exists("/f"));
    drop(writer);

    tokio::time::timeout(Duration::from_secs(1), async {
        while vfs.exists("/f") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the other side committed, or never dropped its writer");
}

/// A change goes to the filesystem whole, as only it knows what gets in the
/// way of what.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn sheets_and_changes_go_to_the_side_with_the_files() {
    use crate::vfs::{
        LocalVfs, PropertyChange, PropertyFieldValue, PropertyPatch, PropertyPatchOp,
        PropertyValuePatch,
    };

    let dir = tempfile::tempdir().unwrap();
    let paths = ["a", "b"].map(|name| {
        let native = dir.path().join(name);
        std::fs::write(&native, b"x").unwrap();
        PathBuf::from_native(&native)
    });
    let remote = connect(Arc::new(LocalVfs::new()));
    let lock = |value| PropertyPatch {
        ops: vec![PropertyPatchOp {
            key: "macos.locked".to_string(),
            op: PropertyValuePatch::SetFlag { value },
        }],
    };
    let locked = async |paths: &[PathBuf]| {
        let sheet = remote.fold_property_sheets(paths).await.unwrap();
        match sheet.groups[0].fields[0].value {
            PropertyFieldValue::Flag { value } => value,
            _ => panic!("not a flag"),
        }
    };

    let change = |sheet, mode_set| PropertyChange {
        sheet,
        mode_set,
        ..Default::default()
    };
    remote
        .apply_properties(&paths[0], &change(lock(true), 0))
        .await
        .unwrap();
    assert_eq!(locked(&paths[..1]).await, Some(true));
    assert_eq!(locked(&paths).await, None);
    remote
        .apply_properties(&paths[0], &change(lock(false), 0o111))
        .await
        .unwrap();
    assert_eq!(locked(&paths).await, Some(false));
    let info = remote.file_info(&paths[0], false).await.unwrap();
    assert_eq!(info.mode.unwrap().0 & 0o111, 0o111);
}

/// A filesystem whose sheets never come. `reading` is held by each read
/// under way.
struct StuckSheets {
    reading: Arc<()>,
}

#[async_trait::async_trait]
impl Vfs for StuckSheets {
    fn descriptor(&self) -> &dyn VfsDescriptor {
        &crate::vfs::S3VfsDescriptor { bucket: None }
    }
    async fn list_files(
        &self,
        _path: &Path,
        _batch_tx: Option<mpsc::Sender<Vec<File>>>,
    ) -> Result<crate::vfs::VfsFileList, Error> {
        Err(Error::not_supported())
    }
    async fn poll_changes(&self, _path: &Path) -> Result<(), Error> {
        Ok(())
    }
    async fn fs_stats(&self, _path: &Path) -> Result<Option<crate::vfs::FsStats>, Error> {
        Ok(None)
    }
    async fn get_property_sheet(&self, _path: &Path) -> Result<PropertySheet, Error> {
        let _reading = self.reading.clone();
        std::future::pending().await
    }
}

#[tokio::test]
async fn dropping_a_sheet_read_stops_it_on_the_other_side() {
    let reading = Arc::new(());
    let remote = connect(Arc::new(StuckSheets {
        reading: reading.clone(),
    }));
    let under_way = async |yes: bool| {
        while (Arc::strong_count(&reading) > 2) != yes {
            tokio::task::yield_now().await;
        }
    };

    let read = tokio::spawn(async move {
        let _ = remote
            .fold_property_sheets(&[PathBuf::from_wire_str("/f")])
            .await;
        // Kept, so that only the call is dropped with this task.
        remote
    });
    tokio::time::timeout(Duration::from_secs(5), under_way(true))
        .await
        .unwrap();
    read.abort();
    tokio::time::timeout(Duration::from_secs(5), under_way(false))
        .await
        .unwrap();
}

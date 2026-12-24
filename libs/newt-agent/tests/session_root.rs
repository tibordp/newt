//! A full-session agent describes its own filesystem to the host, which has
//! no other way to know what it is.

use tokio::io::BufReader;

use newt_common::path::VfsId;
use newt_engine::connect::make_stream;
use newt_engine::vfs::{
    EncodedDescriptor, MountedVfsInfo, NativeFsDescriptor, VfsManager, VfsManagerRemote,
};
use newt_rpc::Communicator;

#[tokio::test]
async fn full_session_agent_describes_its_root() {
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_newt-agent"))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let stream = make_stream(
        BufReader::new(child.stdout.take().unwrap()),
        child.stdin.take().unwrap(),
    );
    let manager = VfsManagerRemote::new(Communicator::new(stream));

    let root: MountedVfsInfo = manager.root().await.unwrap().into();
    assert_eq!(root.vfs_id, VfsId::ROOT);
    assert_eq!(root.origin, None);
    // The agent runs on this machine here, so it describes this machine.
    let expected = EncodedDescriptor::new(&NativeFsDescriptor::this_machine()).decode();
    assert_eq!(format!("{:?}", root.descriptor), format!("{expected:?}"));
}

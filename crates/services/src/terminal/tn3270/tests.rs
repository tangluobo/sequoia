use super::*;
use tokio::net::TcpListener;

#[test]
fn extended_negotiation_handles_split_subcommands_and_iac_escaping() -> Result<()> {
    let mut wire = wire::Wire::default();
    let mut sent = Vec::new();
    let mut records = Vec::new();
    wire.feed(&[255, 253, 40, 255, 250, 40, 8], &mut sent, &mut records)?;
    wire.feed(&[2, 255, 240], &mut sent, &mut records)?;
    assert!(sent.windows(12).any(|part| part == b"IBM-3278-2-E"));
    wire.feed(
        &[
            255, 250, 40, 2, 4, b'I', 255, 240, 255, 250, 40, 3, 4, 255, 240,
        ],
        &mut sent,
        &mut records,
    )?;
    assert!(wire.ready());
    let mut packed = Vec::new();
    wire.frame(&[0xf1, 0xff, 0x41], &mut packed);
    wire.feed(&packed, &mut sent, &mut records)?;
    assert_eq!(records, [vec![0xf1, 0xff, 0x41]]);
    Ok(())
}

#[tokio::test]
async fn loopback_connects_negotiates_and_sends_a_modified_field() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let mut connection = Connection::new("TN3270");
    connection.set("port", listener.local_addr()?.port());
    let peer = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await?;
        socket
            .write_all(&[
                255, 253, 24, 255, 250, 24, 1, 255, 240, 255, 253, 0, 255, 251, 0, 255, 253, 25,
                255, 251, 25,
            ])
            .await?;
        socket
            .write_all(&[
                0xf5, 2, 0x1d, 0x20, 0xc8, 0xd6, 0xe2, 0xe3, 0x11, 0x40, 0x4a, 0x1d, 0x00, 0x13,
                255, 239,
            ])
            .await?;
        let mut received = Vec::new();
        while !received.ends_with(&[255, 239]) {
            let mut chunk = [0; 128];
            let count = socket.read(&mut chunk).await?;
            ensure!(count > 0, "TN3270 closed before replying");
            received.extend_from_slice(&chunk[..count]);
        }
        ensure!(
            received.windows(10).any(|bytes| bytes == b"IBM-3278-2"),
            "Terminal type was not negotiated"
        );
        ensure!(
            received.ends_with(&[0x7d, 0x40, 0x4d, 0x11, 0x40, 0x4b, 0xc1, 0xc2, 255, 239]),
            "The host did not receive the edited field and Enter AID"
        );
        Ok::<(), anyhow::Error>(())
    });
    let mut session = Session::start(&connection, &tokio::runtime::Handle::current())?;
    let display = tokio::time::timeout(Duration::from_secs(5), session.output.recv())
        .await?
        .context("TN3270 screen is missing")?;
    assert!(String::from_utf8_lossy(&display).contains("HOST"));
    session.write(b"AB")?;
    session.write(b"\r")?;
    tokio::time::timeout(Duration::from_secs(5), peer).await???;
    Ok(())
}

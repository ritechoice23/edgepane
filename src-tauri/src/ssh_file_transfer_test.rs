use super::*;
use russh::server::Session;

#[derive(Clone, Default)]
struct TransferServer {
    uploads: Arc<Mutex<HashMap<ChannelId, Vec<u8>>>>,
    received: Arc<Mutex<Vec<u8>>>,
}

impl server::Server for TransferServer {
    type Handler = Self;

    fn new_client(&mut self, _: Option<std::net::SocketAddr>) -> Self {
        self.clone()
    }
}

impl server::Handler for TransferServer {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<server::Auth, Self::Error> {
        Ok(if user == "fixture" && password == "fixture" { server::Auth::Accept } else { server::Auth::Reject { proceed_with_methods: None, partial_success: false } })
    }

    async fn channel_open_session(
        &mut self, _: Channel<server::Msg>, reply: server::ChannelOpenHandle, _: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    async fn exec_request(&mut self, channel: ChannelId, command: &[u8], session: &mut Session) -> Result<(), Self::Error> {
        let command = String::from_utf8_lossy(command);
        session.channel_success(channel)?;
        if command.contains("cat >") {
            self.uploads.lock().unwrap().insert(channel, vec![]);
        } else if command.contains("slow-download") {
            session.data(channel, b"partial".to_vec())?;
        } else {
            let code = if command.contains("id -u") {
                session.data(channel, b"1000\n".to_vec())?;
                0
            } else if command.contains("failed-download") {
                session.data(channel, b"partial".to_vec())?;
                1
            } else if command.contains("ok-download") {
                session.data(channel, vec![0, 1, 255])?;
                0
            } else { 0 };
            session.exit_status_request(channel, code)?;
            session.close(channel)?;
        }
        Ok(())
    }

    async fn data(&mut self, channel: ChannelId, data: &[u8], _: &mut Session) -> Result<(), Self::Error> {
        if let Some(output) = self.uploads.lock().unwrap().get_mut(&channel) { output.extend_from_slice(data); }
        Ok(())
    }

    async fn channel_eof(&mut self, channel: ChannelId, session: &mut Session) -> Result<(), Self::Error> {
        if let Some(output) = self.uploads.lock().unwrap().remove(&channel) {
            *self.received.lock().unwrap() = output;
            session.exit_status_request(channel, 0)?;
            session.close(channel)?;
        }
        Ok(())
    }
}

#[tokio::test]
async fn file_transfers_stream_bytes_and_keep_old_content_on_failure_or_cancel() {
    use russh::server::Server;
    let mut seed = [0; 32];
    getrandom::fill(&mut seed).unwrap();
    let key = PrivateKey::new(ssh_key::private::Ed25519Keypair::from_seed(&seed).into(), "file test").unwrap();
    let fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
    let config = Arc::new(server::Config { keys: vec![key], ..Default::default() });
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = socket.local_addr().unwrap().port();
    let mut server = TransferServer::default();
    let received = server.received.clone();
    let task = tokio::spawn(async move { server.run_on_socket(config, &socket).await });
    let temp = tempfile::tempdir().unwrap();
    let state = crate::commands::AppState::new(temp.path().into(), temp.path().into());
    let request = ConnectReq {
        host: "127.0.0.1".into(), port, user: "fixture".into(), auth: Auth::Password { password: "fixture".into() },
        sudo_password: None, run_as: None, accept_fingerprint: Some(fingerprint), jump_id: None, jump: None,
    };
    let connection = Conn::connect(request.clone(), state.known()).await.unwrap();
    state.register_connection("fixture", connection, request);
    assert!(state.req_of("fixture").unwrap().accept_fingerprint.is_none());
    let original_connection = crate::commands::conn(&state, "fixture").unwrap();
    original_connection.disconnect().await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while !original_connection.is_closed() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }).await.unwrap();
    assert!(crate::reconnect::reconnect_once(&state, "fixture").await.unwrap());
    let connection = crate::commands::conn(&state, "fixture").unwrap();
    assert!(!Arc::ptr_eq(&connection, &original_connection));
    assert_eq!(connection.run_ok("id -u", false).await.unwrap().trim(), "1000");
    let local = temp.path().join("local.bin");
    let original = vec![0, 1, 8, 255].repeat(65_536);
    std::fs::write(&local, &original).unwrap();
    let make_request = |name: &str, upload| crate::commands::TransferRequest {
        job: name.into(), local: local.to_string_lossy().into(), remote: format!("/tmp/files/{name}"),
        upload, directory: false, replace: true, size: 3,
    };
    let (cancel, _) = tokio::sync::watch::channel(false);
    connection.transfer_file(&make_request("upload", true), false, cancel.subscribe(), |_, _| {}).await.unwrap();
    assert_eq!(*received.lock().unwrap(), original);
    assert!(connection.transfer_file(&make_request("failed-download", false), false, cancel.subscribe(), |_, _| {}).await.is_err());
    assert_eq!(std::fs::read(&local).unwrap(), original);
    let slow = make_request("slow-download", false);
    let stop = async {
        tokio::time::sleep(Duration::from_millis(200)).await;
        cancel.send(true).unwrap();
    };
    let (result, ()) = tokio::join!(connection.transfer_file(&slow, false, cancel.subscribe(), |_, _| {}), stop);
    assert_eq!(result.unwrap_err(), "Transfer canceled");
    assert_eq!(std::fs::read(&local).unwrap(), original);
    let (_cancel, receiver) = tokio::sync::watch::channel(false);
    connection.transfer_file(&make_request("ok-download", false), false, receiver, |_, _| {}).await.unwrap();
    assert_eq!(std::fs::read(local).unwrap(), [0, 1, 255]);
    task.abort();
}

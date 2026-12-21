use super::*;
fn app() -> anyhow::Result<(TomatoApp, tempfile::TempDir)> {
    let root = tempfile::tempdir()?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()?;
    Ok((
        TomatoApp::with_repository(
            &egui::Context::default(),
            runtime,
            ConnectionFileRepository::new(root.path().join("connections.json")),
        ),
        root,
    ))
}

fn service_rows(app: &TomatoApp) -> usize {
    db_tree::rows(
        &app.store,
        &app.tabs,
        &app.collapsed,
        db_tree::Hosts {
            remote: &app.remote_hosts,
            backups: &app.backups,
            sql: &app.sql_hosts,
            queries: &app.queries,
            ssh: &app.ssh_hosts,
            local: &app.local_trees,
            mongo: &app.mongo_hosts,
            redis: &app.redis_hosts,
        },
        "",
    )
    .iter()
    .filter(|row| matches!(row.node, db_tree::Node::Ssh(..)))
    .count()
}

#[test]
fn ssh_tree_children_wait_for_the_first_successful_shell() -> anyhow::Result<()> {
    let (mut app, _root) = app()?;
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let mut connection = Connection::new("SSH");
    connection.set("host", "127.0.0.1");
    connection.set("username", "fixture");
    connection.set("password", "fixture-only");
    connection.set("port", listener.local_addr()?.port());
    let id = connection.id.clone();
    app.store.connections.push(connection.clone());
    app.ssh_hosts.entry(id.clone()).or_default();
    assert_eq!(service_rows(&app), 0, "a tool cache does not open the tree");

    app.open_ssh_tree_host(connection.clone());
    app.open_ssh_tree_host(connection.clone());
    assert_eq!(app.tabs.len(), 1, "reuse the tab while it is connecting");
    assert_eq!(service_rows(&app), 0);
    let failed_tab = app.tabs[0].id.clone();
    drop(listener);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        let Panel::Terminal { session, .. } = &mut app.tabs[0].panel else {
            panic!("expected the SSH shell tab");
        };
        if matches!(session.status(), Status::Failed(_)) {
            break;
        }
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "SSH did not report failure"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let ctx = app.context.clone();
    let mut frame = ctx.run_ui(Default::default(), |_| app.logic(&ctx));
    frame.textures_delta.clear();
    assert_eq!(service_rows(&app), 0, "a failed connection leaves a leaf");

    let retry_listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    connection.set("port", retry_listener.local_addr()?.port());
    app.store.connections[0] = connection.clone();
    app.open_ssh_tree_host(connection.clone());
    assert_eq!(app.tabs.len(), 2);
    assert_eq!(service_rows(&app), 0);
    let retry_tab = app.tabs[1].id.clone();
    let host = app.ssh_hosts.get_mut(&id).unwrap();
    assert!(
        !host.shell_ready(&failed_tab),
        "a stale tab cannot open the tree"
    );
    assert!(host.shell_ready(&retry_tab));
    assert_eq!(service_rows(&app), Section::TREE.len());

    app.collapsed.insert(id.clone());
    assert!(!app.ssh_hosts.get_mut(&id).unwrap().shell_ready(&retry_tab));
    assert_eq!(service_rows(&app), 0, "later ready checks respect collapse");
    app.open_connection(connection);
    assert_eq!(
        service_rows(&app),
        0,
        "a separate session respects collapse"
    );
    Ok(())
}

#[test]
fn duplicate_tree_request_during_authentication_does_not_open_another_password_prompt()
-> anyhow::Result<()> {
    let (mut app, _root) = app()?;
    let listener = app
        .runtime
        .as_ref()
        .unwrap()
        .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))?;
    let mut c = Connection::new("SSH");
    c.set("host", "127.0.0.1");
    c.set("username", "fixture");
    c.set("port", listener.local_addr()?.port());
    c.set("password", "fixture-only");
    app.store.connections.push(c.clone());
    app.ssh_tree_request(c.clone(), Operation::Query(Section::Docker));
    assert!(app.ssh_hosts[&c.id].job.is_some());
    c.options.remove("password");
    app.ssh_tree_request(c, Operation::Query(Section::Docker));
    assert!(app.credential.is_none());
    Ok(())
}
#[test]
fn transient_credentials_are_reused_only_for_the_same_public_connection_options()
-> anyhow::Result<()> {
    let (mut app, _root) = app()?;
    let mut c = Connection::new("SSH");
    c.set("host", "127.0.0.1");
    c.set("username", "fixture");
    c.set("password", "fixture-only");
    app.ssh_hosts.entry(c.id.clone()).or_default().credentials = Some(c.clone());
    c.options.remove("password");
    assert_eq!(
        app.cached_ssh_connection(c.clone()).text("password"),
        "fixture-only"
    );
    c.set("port", 2200);
    assert!(app.cached_ssh_connection(c).text("password").is_empty());
    Ok(())
}

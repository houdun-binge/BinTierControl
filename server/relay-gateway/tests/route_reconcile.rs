use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use bintier_relay_gateway::store::{RelayStore, RelayStoreError, RoomKey};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn temp_db(label: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    std::env::temp_dir().join(format!(
        "bintier-relay-routes-{label}-{}-{id}.db",
        std::process::id()
    ))
}

fn room(user_id: i64, network_id: &str) -> RoomKey {
    RoomKey {
        user_id,
        network_id: network_id.to_string(),
    }
}

fn node(id: &str, port: u16) -> (String, String) {
    (id.to_string(), format!("tcp://127.0.0.1:{port}"))
}

#[tokio::test]
async fn route_reconcile_preserves_ports_and_releases_removed_nodes() {
    let path = temp_db("stable");
    let store = RelayStore::open(&path).await.unwrap();
    let room = room(9, "room-a");
    let first = store
        .reconcile_node_routes(
            &room,
            "127.0.0.1",
            42_000,
            42_002,
            &[node("n1", 11001), node("n2", 11002)],
            1,
        )
        .await
        .unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].bind_port, 42_000);
    assert_eq!(first[1].bind_port, 42_001);
    let n1_id = first[0].route_id.clone();
    let n2_id = first[1].route_id.clone();

    let second = store
        .reconcile_node_routes(
            &room,
            "127.0.0.1",
            42_000,
            42_002,
            &[node("n2", 12002), node("n3", 12003)],
            2,
        )
        .await
        .unwrap();
    assert_eq!(second.len(), 2);
    assert_eq!(second[0].route_id, n2_id);
    assert_eq!(second[0].bind_port, 42_001);
    assert_eq!(second[1].node_id, "n3");
    assert_eq!(second[1].bind_port, 42_000);
    assert!(second.iter().all(|route| route.route_id != n1_id));
    assert!(second
        .iter()
        .all(|route| !route.upstream_endpoint.contains("11001")));

    let exhausted = store
        .reconcile_node_routes(
            &room,
            "127.0.0.1",
            42_000,
            42_001,
            &[node("a", 12001), node("b", 12002), node("c", 12003)],
            3,
        )
        .await;
    assert!(matches!(exhausted, Err(RelayStoreError::Invalid(_))));
    let unchanged = store.list_routes_for_room(&room).await.unwrap();
    assert_eq!(unchanged, second);

    let cleared = store
        .reconcile_node_routes(&room, "127.0.0.1", 42_000, 42_002, &[], 4)
        .await
        .unwrap();
    assert!(cleared.is_empty());
    assert!(store.list_routes_for_room(&room).await.unwrap().is_empty());

    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn ports_are_allocated_atomically_across_rooms() {
    let path = temp_db("rooms");
    let store = RelayStore::open(&path).await.unwrap();
    let a = room(1, "room-a");
    let b = room(2, "room-b");
    let routes_a = store
        .reconcile_node_routes(
            &a,
            "127.0.0.1",
            43_000,
            43_009,
            &[node("a1", 11001), node("a2", 11002)],
            1,
        )
        .await
        .unwrap();
    let routes_b = store
        .reconcile_node_routes(
            &b,
            "127.0.0.1",
            43_000,
            43_009,
            &[node("b1", 12001), node("b2", 12002)],
            1,
        )
        .await
        .unwrap();
    let mut all: Vec<u16> = routes_a
        .iter()
        .chain(routes_b.iter())
        .map(|route| route.bind_port)
        .collect();
    all.sort_unstable();
    assert_eq!(all, vec![43_000, 43_001, 43_002, 43_003]);

    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn same_node_in_multiple_rooms_never_reuses_an_occupied_port() {
    let path = temp_db("shared-node");
    let store = RelayStore::open(&path).await.unwrap();
    let a = room(1, "room-a");
    let b = room(2, "room-b");
    let routes_a = store
        .reconcile_node_routes(
            &a,
            "127.0.0.1",
            44_000,
            44_009,
            &[node("shared-node", 11001), node("a-only", 11002)],
            1,
        )
        .await
        .unwrap();
    let routes_b = store
        .reconcile_node_routes(
            &b,
            "127.0.0.1",
            44_000,
            44_009,
            &[node("shared-node", 12001), node("b-only", 12002)],
            1,
        )
        .await
        .unwrap();
    let mut all: Vec<u16> = routes_a
        .iter()
        .chain(routes_b.iter())
        .map(|route| route.bind_port)
        .collect();
    all.sort_unstable();
    assert_eq!(all, vec![44_000, 44_001, 44_002, 44_003]);

    let stable_b = store
        .reconcile_node_routes(
            &b,
            "127.0.0.1",
            44_000,
            44_009,
            &[node("shared-node", 13001)],
            2,
        )
        .await
        .unwrap();
    assert_eq!(stable_b.len(), 1);
    assert_eq!(stable_b[0].node_id, "shared-node");
    assert_eq!(stable_b[0].bind_port, routes_b[0].bind_port);
    assert_eq!(stable_b[0].route_id, routes_b[0].route_id);

    drop(store);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn network_entry_and_route_lease_changes_commit_or_roll_back_together() {
    let path = temp_db("atomic-entry");
    let store = RelayStore::open(&path).await.unwrap();
    sqlx::query(
        "CREATE TABLE networks (\
            user_id INTEGER NOT NULL, id TEXT NOT NULL, \
            networking_method TEXT, peer_urls TEXT, PRIMARY KEY(user_id, id))",
    )
    .execute(store.pool())
    .await
    .unwrap();
    let room = room(9, "room-atomic");
    sqlx::query(
        "INSERT INTO networks (user_id, id, networking_method, peer_urls) \
         VALUES (?1, ?2, 'Standalone', '[]')",
    )
    .bind(room.user_id)
    .bind(&room.network_id)
    .execute(store.pool())
    .await
    .unwrap();

    let peer_json = store
        .reconcile_node_routes_with_network_entry(
            &room,
            "127.0.0.1",
            45_000,
            45_009,
            &[node("atomic-node", 11001)],
            1,
            "Manual",
            |port| format!("tcp://relay.invalid:{port}"),
        )
        .await
        .unwrap();
    assert_eq!(peer_json, r#"["tcp://relay.invalid:45000"]"#);
    let stored: (String, String) = sqlx::query_as(
        "SELECT networking_method, peer_urls FROM networks WHERE user_id = ?1 AND id = ?2",
    )
    .bind(room.user_id)
    .bind(&room.network_id)
    .fetch_one(store.pool())
    .await
    .unwrap();
    assert_eq!(stored, ("Manual".to_string(), peer_json));
    let committed = store.list_routes_for_room(&room).await.unwrap();
    assert_eq!(committed.len(), 1);

    sqlx::query("DELETE FROM networks WHERE user_id = ?1 AND id = ?2")
        .bind(room.user_id)
        .bind(&room.network_id)
        .execute(store.pool())
        .await
        .unwrap();
    let reconcile_error = store
        .reconcile_node_routes_with_network_entry(
            &room,
            "127.0.0.1",
            45_000,
            45_009,
            &[node("replacement", 12002)],
            2,
            "Manual",
            |port| format!("tcp://relay.invalid:{port}"),
        )
        .await;
    assert!(matches!(reconcile_error, Err(RelayStoreError::Invalid(_))));
    assert_eq!(
        store.list_routes_for_room(&room).await.unwrap(),
        committed,
        "官方房间不存在时，新路由必须随事务回滚"
    );
    let clear_error = store
        .clear_room_routes_with_network_entry(&room, "Standalone", "[]")
        .await;
    assert!(matches!(clear_error, Err(RelayStoreError::Invalid(_))));
    assert_eq!(
        store.list_routes_for_room(&room).await.unwrap(),
        committed,
        "官方房间不存在时，端口租约清理必须随事务回滚"
    );

    drop(store);
    let _ = std::fs::remove_file(&path);
}

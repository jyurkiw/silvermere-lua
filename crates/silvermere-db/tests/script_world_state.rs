//! `script_world_state`: the Lua scripts' world-wide saved values, read whole and written
//! through the persistence worker one value at a time.

use crate::common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use silvermere_db::{Persist, PersistConfig, Write};

#[tokio::test]
async fn world_values_round_trip_and_delete() {
    let test = db().await;
    let st = test.script_world_state();
    st.put("harvest:day", "i3").await.unwrap();
    st.put("harvest:top", "j[\"Gorin\",\"Kai\"]").await.unwrap();
    st.put("harvest:day", "i4").await.unwrap();
    assert_eq!(
        st.all().await.unwrap(),
        vec![
            ("harvest:day".to_string(), "i4".to_string()),
            (
                "harvest:top".to_string(),
                "j[\"Gorin\",\"Kai\"]".to_string()
            ),
        ]
    );
    st.delete("harvest:top").await.unwrap();
    assert_eq!(st.all().await.unwrap().len(), 1);
    test.close().await;
}

#[tokio::test]
async fn the_worker_saves_and_deletes_world_values_in_order() {
    let test = db().await;
    let db: Arc<silvermere_db::Db> = Arc::clone(test.db());
    let (persist, worker) = Persist::spawn(db, PersistConfig::default());
    for (key, value) in [
        ("harvest:day", Some("i1")),
        ("harvest:day", Some("i2")),
        ("harvest:boss", Some("b1")),
        ("harvest:boss", None),
    ] {
        persist
            .send(Write::ScriptWorldState {
                key: key.into(),
                value: value.map(str::to_string),
            })
            .await
            .unwrap();
    }
    tokio::time::timeout(Duration::from_secs(30), persist.flush())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(persist.dropped(), 0);
    assert_eq!(
        test.script_world_state().all().await.unwrap(),
        vec![("harvest:day".to_string(), "i2".to_string())]
    );
    drop(persist);
    worker.await.unwrap();
    test.close().await;
}

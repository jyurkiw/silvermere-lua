//! `script_state`: the Lua scripts' saved values, read whole and written through the
//! persistence worker one value at a time.

use crate::common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use silvermere_db::{Persist, PersistConfig, Write};

#[tokio::test]
async fn values_round_trip_and_delete() {
    let test = db().await;
    let mut seq = Seq::new(71);
    let a = new_account(&test, &mut seq, "alice").await;
    let b = new_account(&test, &mut seq, "bob").await;
    let st = test.script_state();
    st.put(a, "tactic", "sDefensive").await.unwrap();
    st.put(a, "quest_step", "i3").await.unwrap();
    st.put(b, "tactic", "sPrecise").await.unwrap();
    st.put(a, "tactic", "sAggressive").await.unwrap();
    assert_eq!(
        st.all().await.unwrap(),
        vec![
            (a, "quest_step".to_string(), "i3".to_string()),
            (a, "tactic".to_string(), "sAggressive".to_string()),
            (b, "tactic".to_string(), "sPrecise".to_string()),
        ]
    );
    st.delete(a, "quest_step").await.unwrap();
    assert_eq!(st.all().await.unwrap().len(), 2);
    test.close().await;
}

#[tokio::test]
async fn the_worker_saves_and_deletes_values_in_order() {
    let test = db().await;
    let mut seq = Seq::new(72);
    let a = new_account(&test, &mut seq, "carol").await;
    let db: Arc<silvermere_db::Db> = Arc::clone(test.db());
    let (persist, worker) = Persist::spawn(db, PersistConfig::default());
    for (key, value) in [
        ("tactic", Some("sBalanced")),
        ("tactic", Some("sTranquil")),
        ("step", Some("i1")),
        ("step", None),
    ] {
        persist
            .send(Write::ScriptState {
                account: a,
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
        test.script_state().all().await.unwrap(),
        vec![(a, "tactic".to_string(), "sTranquil".to_string())]
    );
    drop(persist);
    worker.await.unwrap();
    test.close().await;
}

#[tokio::test]
async fn deleting_the_account_deletes_its_values() {
    let test = db().await;
    let mut seq = Seq::new(73);
    let a = new_account(&test, &mut seq, "dave").await;
    test.script_state()
        .put(a, "tactic", "sAegis")
        .await
        .unwrap();
    test.accounts().delete(a).await.unwrap();
    assert!(test.script_state().all().await.unwrap().is_empty());
    test.close().await;
}

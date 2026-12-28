//! Row SF10 of docs/plans/p6-test-matrix.md.

use std::collections::BTreeSet;

use super::*;
use crate::node_api::npub_str;
use crate::world::Rng;

fn npub(r: &mut Rng) -> Value {
    json!(npub_str(&r.bytes(32).try_into().expect("32")))
}

/// A row of a list, as the `k`th that was made; what it is ordered by is
/// often the same as in others.
fn row(method: &str, k: usize, r: &mut Rng) -> Value {
    let id = hex::encode(r.bytes(16));
    let at = 1_800_000_000 + r.below(9) as u64;
    match method {
        "blocklist.list" => npub(r),
        "contacts.list" | "offers.list" => json!({"npub": npub(r), "lane": k}),
        "requests.list" => json!({"id": id, "npub": npub(r), "received_at": at}),
        "approvals.list" if k.is_multiple_of(3) => {
            json!({"id": format!("request:{id}:{}", npub(r).as_str().expect("npub")), "created_at": at})
        }
        "approvals.list" => json!({"id": format!("call:{k}"), "created_at": at}),
        _ => json!({"id": id, "created_at": at, "name": "x".repeat(k % 200)}),
    }
}

/// All pages of a list that changes between them.
fn walk(method: &str, limit: Option<u32>, mut list: impl FnMut() -> Vec<Value>) -> Vec<Vec<Value>> {
    let (name, _) = list_of(method).expect("a list");
    let mut p = PageParams { after: None, limit };
    let mut pages = Vec::new();
    loop {
        let v = page(method, &p, json!(list())).expect("a page");
        let rows = v[name].as_array().expect("rows");
        assert!(rows.len() == 1 || v.to_string().len() < PAGE_BYTES + 200);
        pages.push(rows.clone());
        if v["next"].is_null() {
            return pages;
        }
        p.after = Some(v["next"].as_str().expect("next").to_owned());
    }
}

/// SF10: a list of any length goes out in pages that fit in a line. Together
/// they are the list, and while rows come and go in between nobody misses one
/// that stays, or sees one twice.
#[test]
fn sf10_lists() {
    let mut r = Rng(910);
    for (method, _, order) in LISTS {
        let mut all: Vec<Value> = (0..5_000).map(|k| row(method, k, &mut r)).collect();
        for limit in [None, Some(1_000), Some(777), Some(u32::MAX)] {
            let pages = walk(method, limit, || all.clone());
            let got: Vec<Value> = pages.concat();
            let most = limit.map_or(MAX_ROWS, |l| (l as usize).min(MAX_ROWS));
            assert!(pages.iter().all(|p| p.len() <= most), "{method}");
            assert_eq!(got.len(), all.len(), "{method}");
            match order {
                Order::AsGiven(_) => assert_eq!(got, all, "{method}"),
                Order::By(f) => assert!(got.is_sorted_by_key(|x| place(x, f)), "{method}"),
            }
        }
        // the database gives them in another order each time, some go, some
        // come; those that never go are only added to
        let stay: BTreeSet<String> = all.iter().take(1_500).map(Value::to_string).collect();
        all.truncate(3_000);
        let mut k = 5_000;
        let pages = walk(method, Some(100), || {
            let now = all.clone();
            for _ in 0..40 {
                k += 1;
                all.push(row(method, k, &mut r));
            }
            if matches!(order, Order::By(_)) {
                for _ in 0..60 {
                    let i = r.below(all.len());
                    if !stay.contains(&all[i].to_string()) {
                        all.swap_remove(i);
                    }
                }
                r.shuffle(&mut all);
            }
            now
        });
        let got: Vec<String> = pages.concat().iter().map(Value::to_string).collect();
        let once: BTreeSet<String> = got.iter().cloned().collect();
        assert_eq!(once.len(), got.len(), "{method}: a row twice");
        assert!(stay.is_subset(&once), "{method}: a row is missing");
    }
}

/// SF10: long rows make short pages, one row at least.
#[test]
fn sf10_long_rows() {
    let long = |k: usize| json!({"id": format!("{k:032x}"), "name": "x".repeat(k * 40_000)});
    let all: Vec<Value> = (0..20).map(long).collect();
    let pages = walk("link.list", None, || all.clone());
    assert_eq!(pages.concat(), all);
    assert!(pages.len() > 7 && pages.iter().all(|p| !p.is_empty()));
    assert_eq!(fitting(&[], 5), 0);
}

/// SF10: what is asked for is taken apart: the page here, the rest for the
/// method; a place that is none is refused and not read as the end.
#[test]
fn sf10_places() {
    let raw = |v: Value| serde_json::value::to_raw_value(&v).expect("raw");
    let (p, rest) = split(
        "approvals.list",
        Some(&raw(
            json!({"settled": true, "limit": 5, "after": "1:call:2"}),
        )),
    )
    .expect("split");
    assert_eq!((p.limit, p.after.as_deref()), (Some(5), Some("1:call:2")));
    assert_eq!(rest.expect("rest").get(), r#"{"settled":true}"#);
    for not in [
        json!({"limit": -1}),
        json!({"limit": "9"}),
        json!({"after": 9}),
    ] {
        let e = split("contacts.list", Some(&raw(not))).expect_err("no page");
        assert_eq!(e.app_code(), Some("invalid_params"));
    }
    // another method keeps all of its own
    let its = json!({"after": 9, "limit": 1});
    let (p, rest) = split("messages.list", Some(&raw(its.clone()))).expect("split");
    assert_eq!(p, PageParams::default());
    assert_eq!(rest.expect("rest").get(), its.to_string());

    let mut r = Rng(911);
    for (method, ..) in LISTS {
        let all: Vec<Value> = (1..30).map(|k| row(method, k, &mut r)).collect();
        for not in ["", "zz:zz", "1800000003", "npub1zz", "call:1", ":"] {
            let after = Some(not.to_owned());
            let p = PageParams { after, limit: None };
            let e = page(method, &p, json!(all)).expect_err(method);
            assert_eq!(e.app_code(), Some("invalid_params"), "{method}: {not}");
        }
        let p = PageParams {
            after: Some("zz".into()),
            limit: None,
        };
        let v = page(method, &p, json!([])).expect("of nothing");
        assert!(v["next"].is_null());
    }
    let answer = json!({"list": [1, 2]});
    let same = page("info", &PageParams::default(), answer.clone()).expect("as it is");
    assert_eq!(same, answer);
}

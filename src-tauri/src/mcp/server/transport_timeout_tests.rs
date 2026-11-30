use super::*;
use serde_json::json;

#[tokio::test]
async fn response_timeout_preserves_identity_and_worker_completion() {
    let operation = json!("a4479f18-706c-4e56-98cc-f2b461427968");
    let expected = json!({"ok":true,"operationId":operation,"data":{"saved":true}});
    let (started, running) = tokio::sync::oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let (completed, completion) = tokio::sync::oneshot::channel();
    let result = expected.clone();
    let work = tokio::task::spawn_blocking(move || {
        started.send(()).unwrap();
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        completed.send(result.clone()).unwrap();
        result
    });
    running.await.unwrap();

    let pending = await_native_work(work, Some(operation.clone()), Duration::ZERO).await;
    assert_eq!(pending["ok"], false, "{pending}");
    assert_eq!(pending["error"]["code"], "outcome_pending", "{pending}");
    assert_eq!(pending["operationId"], operation, "{pending}");
    release.send(()).unwrap();
    let receipt = tokio::time::timeout(Duration::from_secs(5), completion)
        .await.unwrap().unwrap();
    assert_eq!(receipt, expected);
}

#[tokio::test]
async fn completed_worker_returns_its_native_outcome() {
    let result = json!({"ok":false,"error":{"code":"outcome_uncertain"},"operationId":"retained"});
    let expected = result.clone();
    let work = tokio::task::spawn_blocking(move || result);
    assert_eq!(
        await_native_work(work, Some(json!("retained")), Duration::from_secs(5)).await,
        expected,
    );
}

#[tokio::test]
async fn failed_worker_keeps_operation_identity() {
    let work = tokio::task::spawn_blocking(|| -> Value { panic!("worker fixture") });
    let failure = await_native_work(work, Some(json!("retained")), Duration::from_secs(5)).await;
    assert_eq!(failure["error"]["code"], "native_failure", "{failure}");
    assert_eq!(failure["operationId"], "retained", "{failure}");
}

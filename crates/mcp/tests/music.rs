use astrae_mcp::Server;
use serde_json::{Value, json};

fn request(server: &mut Server, method: &str, params: Value) -> Value {
    let request = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
    serde_json::from_str(&server.handle_line(&request.to_string()).unwrap()).unwrap()
}
fn call(server: &mut Server, name: &str, args: Value) -> Value {
    request(server, "tools/call", json!({"name":name,"arguments":args}))
}
fn payload(response: Value) -> Value {
    assert_eq!(response["result"]["isError"], false, "{response}");
    serde_json::from_str(response["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn author_preview_save_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Server::music(dir.path()).unwrap();
    let list = request(&mut s, "tools/list", json!({}));
    assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 5);
    let catalog = payload(call(&mut s, "music_catalog", json!({})));
    assert!(catalog["instruments"]["piano"].is_string());
    let mut score = payload(call(
        &mut s,
        "music_compose",
        json!({"style":"quiet_piano","bars":1,"bpm":120}),
    ))["score"]
        .take();
    score["tracks"][0]["notes"][0]["pitch"] = json!(61);
    let preview = call(
        &mut s,
        "music_preview",
        json!({"source":{"score":score},"start":1.9,"seconds":0.25}),
    );
    let sound = &preview["result"]["content"][1];
    assert_eq!(sound["mimeType"], "audio/wav");
    assert!(sound["data"].as_str().unwrap().starts_with("UklGR"));
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    let args = json!({"source":{"score":score},"name":"draft1"});
    let info = payload(call(&mut s, "music_render", args.clone()));
    assert_eq!(info["frames"], 88200);
    let path = dir.path().join("draft1/track.wav");
    let wav = std::fs::read(&path).unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(
        call(&mut s, "music_render", args)["result"]["isError"],
        true
    );
    assert_eq!(std::fs::read(path).unwrap(), wav);
    let reopened = payload(call(&mut s, "music_read", json!({"name":"draft1"})));
    assert_eq!(reopened["score"], score);
    payload(call(
        &mut s,
        "music_render",
        json!({"name":"copy","source":{"saved":"draft1"}}),
    ));
    assert_eq!(
        std::fs::read(dir.path().join("copy/track.wav")).unwrap(),
        wav
    );
}

#[test]
fn reject_invalid_scores_and_paths_without_writes() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = Server::music(dir.path()).unwrap();
    for name in ["..", "../outside", "C:/absolute", "A/B", "con", ""] {
        let r = call(
            &mut s,
            "music_render",
            json!({"name":name,"source":{"draft":{"style":"pulse"}}}),
        );
        assert_eq!(r["result"]["isError"], true);
    }
    let bad = call(
        &mut s,
        "music_render",
        json!({"name":"long","source":{"draft":{"style":"pulse","bars":128,"bpm":30}}}),
    );
    assert_eq!(bad["result"]["isError"], true);
    assert!(call(&mut s, "music_catalog", json!({"bad":true}))["error"].is_object());
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
}

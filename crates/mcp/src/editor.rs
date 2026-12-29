use super::{Server, Value, json};
use astrae_editor_ipc::Client;
use astrae_editor_protocol as protocol;
use protocol::{Access, Command, Reply, Status};

impl Server {
    pub fn editor(path: &std::path::Path) -> anyhow::Result<Self> {
        Ok(Self {
            editor: Some(Client::new(path)?),
            ..Self::default()
        })
    }
}

fn id(value: Option<Value>, name: &str) -> Result<String, String> {
    match value {
        Some(Value::String(s)) if protocol::valid_id(&s) => Ok(s),
        _ => Err(format!("Missing or invalid {name}")),
    }
}

pub(super) fn call(client: &mut Client, name: &str, mut arguments: Value) -> Result<Value, String> {
    let object = arguments
        .as_object_mut()
        .ok_or("arguments must be an object")?;
    let session = object.remove("session_id");
    let request = object.remove("request_id");
    let command = Command::parse(name, arguments)?;
    let mut result = if command.access() == Access::Discover {
        if session.is_some() || request.is_some() {
            return Err("editor_sessions takes no arguments".into());
        }
        match client.sessions() {
            Ok(sessions) => Reply::ok(
                json!({"sessions":sessions,"capabilities":["scene","dialogue","character","dataset","assets","saved","live","ui","capture"],"version":protocol::VERSION}),
            ),
            Err(e) => Reply::failed("discovery_failed", e),
        }
    } else {
        let session = id(session, "session_id")?;
        let request = match command.access() {
            Access::Read if request.is_some() => {
                return Err("Read requests do not use request_id".into());
            }
            Access::Read => None,
            _ => Some(id(request, "request_id")?),
        };
        client.call(&session, request, command)
    };
    let mut content = vec![];
    if let Some(data) = result.png.take() {
        content.push(json!({"type":"image","data":data,"mimeType":"image/png"}));
    }
    content.push(
        json!({"type":"text","text":serde_json::to_string(&result).map_err(|e|e.to_string())?}),
    );
    Ok(
        json!({"isError":matches!(result.status,Status::Failed|Status::Partial|Status::Cancelled),"content":content,"structuredContent":result}),
    )
}

//! Minimal Telegram Bot API client: who the bot is, who wrote `/start` to it
//! and sending plain text. The token is part of every URL, so no error text
//! ever includes the URL or the token.

use std::time::Duration;

use serde_json::{Value, json};

pub const BASE_URL: &str = "https://api.telegram.org";
const TIMEOUT: Duration = Duration::from_secs(15);
const MAX_ANSWER_BYTES: u64 = 1 << 20;

/// The private chat that sent `/start` to the bot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chat {
    pub id: i64,
    pub name: String,
}

pub struct Api {
    base: String,
    token: String,
    agent: ureq::Agent,
}

/// Shape of BotFather tokens: `<bot id>:<secret>`.
pub fn valid_token(token: &str) -> bool {
    let Some((id, secret)) = token.split_once(':') else { return false };
    (5..=15).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_digit())
        && (30..=64).contains(&secret.len())
        && secret.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

impl Api {
    pub fn new(base: &str, token: &str) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into();
        Self { base: base.trim_end_matches('/').to_owned(), token: token.to_owned(), agent }
    }

    /// The bot's @username.
    pub fn bot_name(&self) -> Result<String, String> {
        let me = self.call("getMe", &json!({}))?;
        me.get("username")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| "Telegram no devolvió el nombre del bot.".to_owned())
    }

    // DEFERRED(D-5)
    /// The newest private chat whose last pending message is `/start`.
    pub fn start_chat(&self) -> Result<Option<Chat>, String> {
        let updates = self.call("getUpdates", &json!({ "allowed_updates": ["message"] }))?;
        let found = updates.as_array().into_iter().flatten().rev().find_map(|update| {
            let message = update.get("message")?;
            let text = message.get("text")?.as_str()?;
            if text.split_whitespace().next() != Some("/start") {
                return None;
            }
            let chat = message.get("chat")?;
            if chat.get("type")?.as_str()? != "private" {
                return None;
            }
            let name = chat
                .get("username")
                .and_then(Value::as_str)
                .map(|user| format!("@{user}"))
                .or_else(|| chat.get("first_name").and_then(Value::as_str).map(str::to_owned))
                .unwrap_or_default();
            Some(Chat { id: chat.get("id")?.as_i64()?, name })
        });
        Ok(found)
    }

    /// Sends plain text (no parse mode, so nothing in it is interpreted).
    pub fn send(&self, chat: i64, text: &str) -> Result<(), String> {
        self.call("sendMessage", &json!({ "chat_id": chat, "text": text })).map(|_| ())
    }

    fn call(&self, method: &str, body: &Value) -> Result<Value, String> {
        let url = format!("{}/bot{}/{method}", self.base, self.token);
        let mut response = self.agent.post(&url).send_json(body).map_err(|error| {
            format!("No se pudo contactar con Telegram: {}", self.hide(&error.to_string()))
        })?;
        let status = response.status().as_u16();
        let answer: Value =
            response
                .body_mut()
                .with_config()
                .limit(MAX_ANSWER_BYTES)
                .read_json()
                .map_err(|_| format!("Telegram respondió HTTP {status} sin JSON válido."))?;
        if answer.get("ok").and_then(Value::as_bool) == Some(true) {
            return Ok(answer.get("result").cloned().unwrap_or(Value::Null));
        }
        Err(match status {
            401 | 404 => "Telegram rechazó el token del bot.".to_owned(),
            403 => "El bot no puede escribirte: vuelve a enviarle /start.".to_owned(),
            429 => {
                let wait = answer.pointer("/parameters/retry_after").and_then(Value::as_u64);
                format!("Telegram pide esperar {} s.", wait.unwrap_or(1))
            }
            _ => {
                let detail = answer.get("description").and_then(Value::as_str).unwrap_or("");
                format!("Telegram respondió HTTP {status}: {}", self.hide(detail))
            }
        })
    }

    fn hide(&self, text: &str) -> String {
        text.replace(&self.token, "«token»")
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    pub(crate) const TOKEN: &str = "123456789:AAH_fake-token-for-tests-only-000000";

    /// One-shot HTTP server; returns its base URL and the raw request it got.
    pub(crate) fn serve(status: &str, body: &'static str) -> (String, thread::JoinHandle<String>) {
        let (base, handle) = serve_many(vec![(status.to_owned(), body)]);
        (base, thread::spawn(move || handle.join().expect("server").remove(0)))
    }

    /// Answers one connection per reply, in order; returns the raw requests.
    pub(crate) fn serve_many(
        replies: Vec<(String, &'static str)>,
    ) -> (String, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let base = format!("http://127.0.0.1:{}", listener.local_addr().expect("addr").port());
        let handle = thread::spawn(move || {
            replies
                .into_iter()
                .map(|(status, body)| {
                    let (mut stream, _) = listener.accept().expect("accept");
                    let request = read_request(&mut stream);
                    let reply = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    stream.write_all(reply.as_bytes()).expect("write");
                    request
                })
                .collect()
        });
        (base, handle)
    }

    fn read_request(stream: &mut std::net::TcpStream) -> String {
        let mut request = Vec::new();
        let mut buffer = [0u8; 8192];
        loop {
            let read = stream.read(&mut buffer).expect("read");
            request.extend_from_slice(&buffer[..read]);
            let text = String::from_utf8_lossy(&request);
            let Some(end) = text.find("\r\n\r\n") else {
                if read == 0 {
                    break;
                }
                continue;
            };
            let length = text[..end]
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase().strip_prefix("content-length: ").map(str::to_owned)
                })
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if request.len() >= end + 4 + length || read == 0 {
                break;
            }
        }
        String::from_utf8_lossy(&request).into_owned()
    }

    #[test]
    fn accepts_only_botfather_shaped_tokens() {
        assert!(valid_token(TOKEN));
        for bad in [
            "",
            "123456789",
            "abc:AAH_fake-token-for-tests-only-000000",
            "1234:short",
            "123456789:with space in the secret part xx",
        ] {
            assert!(!valid_token(bad), "{bad}");
        }
    }

    #[test]
    fn reads_the_bot_name_from_get_me() {
        let (base, server) = serve(
            "200 OK",
            r#"{"ok":true,"result":{"id":1,"is_bot":true,"username":"zu_term_bot"}}"#,
        );
        assert_eq!(Api::new(&base, TOKEN).bot_name().as_deref(), Ok("zu_term_bot"));
        let request = server.join().expect("server");
        assert!(request.starts_with(&format!("POST /bot{TOKEN}/getMe ")), "{request}");
    }

    #[test]
    fn finds_the_newest_private_start_message() {
        let (base, server) = serve(
            "200 OK",
            r#"{"ok":true,"result":[
              {"update_id":1,"message":{"text":"/start","chat":{"id":11,"type":"private","first_name":"Ana"}}},
              {"update_id":2,"message":{"text":"/start","chat":{"id":-5,"type":"group","title":"x"}}},
              {"update_id":3,"message":{"text":"/start hola","chat":{"id":22,"type":"private","username":"ana_dev"}}},
              {"update_id":4,"message":{"text":"gracias","chat":{"id":33,"type":"private","first_name":"Eve"}}}
            ]}"#,
        );
        let chat = Api::new(&base, TOKEN).start_chat().expect("updates");
        assert_eq!(chat, Some(Chat { id: 22, name: "@ana_dev".into() }));
        server.join().expect("server");
    }

    #[test]
    fn sends_plain_text_without_parse_mode() {
        let (base, server) = serve("200 OK", r#"{"ok":true,"result":{"message_id":9}}"#);
        Api::new(&base, TOKEN).send(22, "hola <b>x</b>").expect("send");
        let request = server.join().expect("server");
        let body: Value =
            serde_json::from_str(request.split("\r\n\r\n").nth(1).expect("body")).expect("json");
        assert_eq!(body, json!({ "chat_id": 22, "text": "hola <b>x</b>" }));
    }

    #[test]
    fn explains_errors_without_leaking_the_token() {
        let (base, server) = serve(
            "401 Unauthorized",
            r#"{"ok":false,"error_code":401,"description":"Unauthorized"}"#,
        );
        assert_eq!(
            Api::new(&base, TOKEN).bot_name(),
            Err("Telegram rechazó el token del bot.".into())
        );
        server.join().expect("server");

        let (base, server) = serve(
            "429 Too Many Requests",
            r#"{"ok":false,"error_code":429,"description":"Too Many Requests","parameters":{"retry_after":7}}"#,
        );
        assert_eq!(Api::new(&base, TOKEN).send(1, "x"), Err("Telegram pide esperar 7 s.".into()));
        server.join().expect("server");

        let closed = TcpListener::bind("127.0.0.1:0").expect("bind");
        let base = format!("http://127.0.0.1:{}", closed.local_addr().expect("addr").port());
        drop(closed);
        let error = Api::new(&base, TOKEN).bot_name().expect_err("refused");
        assert!(error.starts_with("No se pudo contactar con Telegram"), "{error}");
        assert!(!error.contains(TOKEN) && !error.contains("AAH_"), "{error}");
    }
}

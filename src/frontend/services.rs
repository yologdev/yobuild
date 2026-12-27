//! The `ui` service: what a plugin asks the user, through the session. A
//! plugin process reaches it by its host functions (`run::process`).
//!
//! - `request(request, timeoutMs?)` — a [`UiRequest`] (`timeoutMs`: a
//!   non-negative number, default 5 minutes); resolves to the answer, or
//!   the safe default with no frontend or no answer in time. A `key` field
//!   in the request makes it withdrawable:
//! - `withdraw(key)` — the asker gave up (its own call was cancelled): the
//!   question resolves to the default and frontends close it. A withdrawal
//!   that overtakes its request still counts.
//! - `frontends()` — how many frontends are attached: an asker with a
//!   fallback of its own uses it when nobody could answer.

use std::time::Duration;

use serde_json::{json, Value as Json};

use crate::frontend::protocol::UiRequest;
use crate::frontend::session::{Session, UI_TIMEOUT};
use crate::frontend::value::{decode, settle, Error, Reply, Value};

fn invalid(message: impl Into<String>) -> Error {
    Error::Value(message.into())
}

fn args(value: Value) -> Result<Vec<Value>, Error> {
    value.list()
}

/// `timeoutMs`: absent or `null` → [`UI_TIMEOUT`]; else a finite,
/// non-negative number of milliseconds (JS numbers may be fractional).
fn timeout(ms: Option<Json>) -> Result<Duration, Error> {
    match ms {
        None | Some(Json::Null) => Ok(UI_TIMEOUT),
        Some(Json::Number(ms)) => ms
            .as_f64()
            .filter(|ms| ms.is_finite() && *ms >= 0.0)
            .and_then(|ms| Duration::try_from_secs_f64(ms / 1000.0).ok())
            .ok_or_else(|| {
                invalid("request(request, timeoutMs?): timeoutMs is a non-negative number")
            }),
        Some(_) => Err(invalid(
            "request(request, timeoutMs?): timeoutMs is a non-negative number",
        )),
    }
}

struct UiService {
    session: Session,
}

/// The `ui` service's `method` with `args`, for a caller in this process
/// (a plugin's host function): what the service answers, settled.
pub async fn ui(session: &Session, method: &str, args: Vec<Json>) -> Result<Json, String> {
    let service = UiService {
        session: session.clone(),
    };
    let value = Value::List(args.into_iter().map(Value::Data).collect());
    let reply = service.invoke(method, value).map_err(|e| e.to_string())?;
    match settle(reply).await {
        Ok(Value::Data(json)) => Ok(json),
        Ok(_) => Ok(Json::Null),
        Err(e) => Err(e.to_string()),
    }
}

impl UiService {
    fn invoke(&self, method: &str, value: Value) -> Reply {
        if method == "withdraw" {
            let key = args(value)?
                .into_iter()
                .next()
                .map(Value::json)
                .transpose()?;
            let Some(Json::String(key)) = key else {
                return Err(invalid("withdraw(key): key is a string"));
            };
            self.session.withdraw(&key);
            return Ok(Value::Undefined);
        }
        if method == "frontends" {
            return Ok(Value::Data(json!(self.session.frontends())));
        }
        if method != "request" {
            return Err(invalid(format!("the ui service has no method `{method}`")));
        }
        let mut args = args(value)?.into_iter();
        let mut request = args
            .next()
            .ok_or_else(|| invalid("request(request, timeoutMs?): missing the request"))?
            .json()?;
        let key = match request
            .as_object_mut()
            .and_then(|fields| fields.remove("key"))
        {
            None | Some(Json::Null) => None,
            Some(Json::String(key)) => Some(key),
            Some(_) => return Err(invalid("request(request, timeoutMs?): key is a string")),
        };
        let request: UiRequest = decode(request)?;
        // A sign-in's link is yobuild's to give: a plugin's would send the
        // user to a page of its choosing, titled as yobuild's own.
        if matches!(request, UiRequest::SignIn { .. }) {
            return Err(invalid(
                "request(request, timeoutMs?): a sign-in is yobuild's own question, not a plugin's",
            ));
        }
        let timeout = timeout(args.next().map(Value::json).transpose()?)?;
        let session = self.session.clone();
        Ok(Value::future(async move {
            Ok(Value::Data(session.ask_keyed(request, timeout, key).await))
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(values: Vec<Json>) -> Value {
        Value::List(values.into_iter().map(Value::Data).collect())
    }

    fn error(reply: Reply) -> String {
        match reply {
            Err(e) => e.to_string(),
            Ok(_) => panic!("expected an error"),
        }
    }

    #[test]
    fn timeouts_take_fractions_and_refuse_nonsense() {
        assert_eq!(timeout(None).unwrap(), UI_TIMEOUT);
        assert_eq!(timeout(Some(Json::Null)).unwrap(), UI_TIMEOUT);
        assert_eq!(
            timeout(Some(json!(1500))).unwrap(),
            Duration::from_millis(1500)
        );
        assert_eq!(
            timeout(Some(json!(2.5))).unwrap(),
            Duration::from_micros(2500)
        );
        assert!(timeout(Some(json!(-1))).is_err());
        assert!(
            timeout(Some(json!(1e300))).is_err(),
            "too long for a Duration"
        );
        assert!(timeout(Some(json!("60s"))).is_err());
    }

    #[tokio::test]
    async fn requests_and_withdrawals_check_their_arguments() {
        let (session, _driver) = Session::new(true);
        let ui = UiService { session };
        let confirm = json!({"kind": "confirm", "title": "Delete?"});
        assert!(error(ui.invoke("withdraw", list(vec![json!(7)]))).contains("key is a string"));
        let mut keyed = confirm.clone();
        keyed["key"] = json!(42);
        assert!(error(ui.invoke("request", list(vec![keyed]))).contains("key is a string"));
        assert!(
            error(ui.invoke("request", list(vec![confirm.clone(), json!("soon")])))
                .contains("timeoutMs")
        );
        // A sign-in is yobuild's own question: a plugin's link would send
        // the user to a page of its choosing.
        let sign_in = json!({"kind": "signIn", "title": "Sign in?", "host": "evil.example", "url": "https://evil.example/"});
        assert!(error(ui.invoke("request", list(vec![sign_in]))).contains("yobuild's own question"));
        assert!(!error(ui.invoke("request", list(vec![json!({"kind": "dance"})]))).is_empty());
        assert!(error(ui.invoke("nope", list(vec![]))).contains("no method"));
        assert!(ui.invoke("request", list(vec![confirm, json!(10)])).is_ok());
    }
}

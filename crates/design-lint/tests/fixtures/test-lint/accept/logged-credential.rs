//! Credentials sent after a question about the log, and requests that carry none.

use craft_http_log::{records_bytes, records_bytes as asks_by_another_name};
use ureq::http::header;

const VERSION_HEADER: &str = "X-GitHub-Api-Version";

pub fn chained(agent: &ureq::Agent, token: &str) -> Sent {
    if records_bytes() {
        return Err(refused());
    }
    agent.get(URL).header("Authorization", format!("Bearer {token}")).call()
}

pub fn without_a_credential(agent: &ureq::Agent, etag: &str) -> Sent {
    let request = agent.get(URL).header("Accept", "text/plain").header(VERSION_HEADER, "2022-11-28");
    let request = request.header(header::IF_NONE_MATCH, etag).header("Idempotency-Key", ID);
    request.query("page_token", etag).send_form([("grant_type", "device")])
}

pub fn reads_an_answer(answer: &ureq::http::Response<ureq::Body>) -> Option<&Value> {
    answer.headers().get("authorization")
}

pub fn for_tests_of_the_server(agent: &ureq::Agent) -> Sent {
    // http/logged-credential: allow(the server on this computer takes any token)
    agent.get(URL).header("Authorization", "Bearer any").call()
}

pub struct Client {
    agent: ureq::Agent,
}

impl Client {
    fn with_token(&self, request: Request) -> Request {
        request.header("Authorization", self.token())
    }

    pub fn read(&self) -> Sent {
        self.refuse_when_logged()?;
        self.with_token(self.agent.get(URL)).call()
    }

    pub fn write(&self) -> Sent {
        Self::refuse(self)?;
        self.send_all()
    }

    fn send_all(&self) -> Sent {
        parts().map(|part| self.with_token(self.agent.post(URL)).send(part)).collect()
    }

    fn refuse_when_logged(&self) -> Result<(), Error> {
        refuse_when_logged(self.token())
    }

    fn refuse(client: &Self) -> Result<(), Error> {
        client.token().map_or(Ok(()), refuse_when_logged)
    }
}

fn refuse_when_logged(token: Option<&str>) -> Result<(), Error> {
    if token.is_some() && records_bytes() { Err(refused()) } else { Ok(()) }
}

/// A request of this file's own, which another function sends.
impl Request {
    pub fn bearer(self, token: &str) -> Self {
        self.header("Authorization", token)
    }
}

pub fn in_a_query(agent: &ureq::Agent, token: &str) -> Sent {
    if asks_by_another_name() || craft::http_log::records_addresses() {
        return Err(refused());
    }
    agent.get(URL).query("access_token", token).query_pairs([("sort", "token")]).call()
}

pub fn answers(token: &str) -> Answer {
    let mut answer = ureq::http::Response::builder().header("Set-Cookie", token);
    answer = answer.header("X-Session", token);
    answer.body(())
}

pub fn with_a_token_if_there_is_one(agent: &ureq::Agent, token: Option<&str>) -> Sent {
    if token.is_some_and(|token| !token.is_empty() && records_bytes()) {
        return Err(refused());
    }
    let form = [("grant_type", "password"), ("password", token.unwrap_or_default())];
    let form = without_secrets(form);
    #[cfg(windows)]
    agent.get(URL).header("Authorization", token.unwrap_or_default()).call()?;
    agent.post(URL).send_form(form)
}

mod native {
    use super::*;

    const VERSION_HEADER: &str = "Accept-Version";

    pub fn chained(agent: &ureq::Agent, token: &str) -> Sent {
        super::refuse_when_logged(Some(token))?;
        agent.get(URL).header(VERSION_HEADER, "2").header("Authorization", token).call()
    }
}

pub async fn sends_in_an_async_block(agent: &ureq::Agent, token: &str) -> Sent {
    async {
        if records_bytes() {
            return Err(refused());
        }
        agent.get(URL).header("Authorization", token).call()
    }
    .await
}

pub fn changes_response_headers(token: Value) -> Option<Answer> {
    let mut answer = (ureq::http::Response::builder().body(())).ok()?;
    answer.headers_mut().append(header::SET_COOKIE, token.clone());
    let mut builder = ureq::http::Response::builder();
    (builder.headers_mut()?).insert(header::SET_COOKIE, token.clone());
    (ureq::http::Response::builder().body(()).expect("response")).headers_mut().append(header::SET_COOKIE, token);
    Some(builder.body(()))
}

pub fn uses_raw_setters_after_asking(agent: &ureq::Agent, token: &str) -> Sent {
    if records_bytes() || craft::http_log::records_addresses() {
        return Err(refused());
    }
    agent.get(URL)
        .header_raw("Authorization", token.as_bytes())
        .query_raw("access_token", token)
        .query_pairs_raw([("refresh_token", token)])
        .call()
}

pub fn sends_the_outer_form(agent: &ureq::Agent, secret: &str) -> Sent {
    let form = [("client_id", ID)];
    {
        let mut form = vec![("client_id", ID)];
        form.push(("client_secret", secret));
    }
    agent.post(URL).send_form(form)
}

pub fn replaces_secret_fields(agent: &ureq::Agent, secret: &str) -> Sent {
    let mut form = [("client_secret", secret)];
    {
        form = [("client_id", ID)];
    }
    agent.post(URL).send_form(form)
}

pub fn sends_the_closure_form(agent: &ureq::Agent, secret: &str) -> Sent {
    let form = vec![("client_secret", secret)];
    let send = |form: [(&str, &str); 1]| agent.post(URL).send_form(form);
    drop(form);
    send([("client_id", ID)])
}

pub fn sends_public_forms(agent: &ureq::Agent, secret: &str) -> Result<(), Error> {
    let form = vec![("client_secret", secret)];
    for mut form in [vec![("client_id", ID)]] {
        form.push(("client_secret", secret));
    }
    for form in [vec![("client_id", ID)]] {
        agent.post(URL).send_form(form)?;
    }
    drop(form);
    Ok(())
}

pub fn sends_public_forms_in_patterns(agent: &ureq::Agent, secret: &str, public: Option<[(&str, &str); 1]>) -> Result<(), Error> {
    let form = vec![("client_secret", secret)];
    match public {
        Some(form) => {
            agent.post(URL).send_form(form)?;
        }
        None => {}
    }
    if let Some(form) = public {
        agent.post(URL).send_form(form)?;
    }
    let mut next = public;
    while let Some(form) = next.take() {
        agent.post(URL).send_form(form)?;
    }
    drop(form);
    Ok(())
}

pub fn uses_a_local_public_header_name(agent: &ureq::Agent) -> Sent {
    let key = "Accept";
    agent.get(URL).header(key, "text/plain").call()
}

pub fn changes_received_headers(agent: &ureq::Agent, token: Value) -> Sent {
    let mut answer = agent.get(URL).call()?;
    answer.headers_mut().append(header::SET_COOKIE, token);
    Ok(answer)
}

pub fn changes_headers_in_the_response_chain(agent: &ureq::Agent, token: Value) -> Result<(), Error> {
    agent.get(URL).call()?.headers_mut().insert(header::SET_COOKIE, token.clone());
    agent.post(URL).send_empty()?.headers_mut().append(header::SET_COOKIE, token);
    Ok(())
}

pub fn changes_headers_after_run(agent: &ureq::Agent, request: ureq::http::Request<()>, token: Value) -> Result<(), Error> {
    agent.run(request)?.headers_mut().insert(header::SET_COOKIE, token.clone());
    let mut answer = ureq::run(ureq::http::Request::new(()))?;
    answer.headers_mut().append(header::SET_COOKIE, token);
    Ok(())
}

fn retry(agent: &ureq::Agent, token: &str, left: usize) -> Sent {
    agent.get(URL).header("Authorization", token).call().or_else(|error| {
        if left == 0 { Err(error) } else { retry(agent, token, left - 1) }
    })
}

pub fn sends_with_retries(agent: &ureq::Agent, token: &str) -> Sent {
    use craft::http_log as log;

    if log::records_bytes() {
        return Err(refused());
    }
    retry(agent, token, 2)
}

pub fn named_by_an_alias(agent: &ureq::Agent, version: &str) -> Sent {
    let key = "Accept";
    let alias = key;
    agent.get(URL).header(alias, version).call()
}

pub fn asks_in_a_macro(agent: &ureq::Agent, token: &str) -> Sent {
    if matches!(craft_http_log::records_bytes(), true) {
        return Err(refused());
    }
    agent.get(URL).header("Authorization", token).call()
}

fn first(left: usize) -> Result<(), Error> {
    second(left)?;
    guard()
}

pub fn asks_through_a_circle(agent: &ureq::Agent, token: &str) -> Sent {
    second(1)?;
    agent.get(URL).header("Authorization", token).call()
}

fn second(left: usize) -> Result<(), Error> {
    if left == 0 { Ok(()) } else { first(left - 1) }
}

fn guard() -> Result<(), Error> {
    if craft_http_log::records_bytes() { Err(refused()) } else { Ok(()) }
}

fn ping(agent: &ureq::Agent, token: &str, left: usize) -> Sent {
    agent.get(URL).header("Authorization", token).call().or_else(|_| pong(agent, token, left))
}

fn pong(agent: &ureq::Agent, token: &str, left: usize) -> Sent {
    let sent = agent.get(URL).header("Authorization", token).call();
    if left == 0 { sent } else { ping(agent, token, left - 1) }
}

pub fn asks_before_a_circle(agent: &ureq::Agent, token: &str) -> Sent {
    guard()?;
    pong(agent, token, 2)
}

pub fn asks_for_a_helper(agent: &ureq::Agent, token: &str) -> Sent {
    guard()?;
    deliver(agent, token)
}

fn deliver(agent: &ureq::Agent, token: &str) -> Sent {
    agent.get(URL).header("Authorization", token).call()
}

pub fn names_a_closure_like_the_helper(count: &Cell<u32>) {
    let deliver = || count.set(count.get() + 1);
    deliver();
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_token_is_sent() {
        ureq::get(URL).header("Authorization", "Bearer t").call().unwrap();
    }
}

#[cfg(any(test, feature = "testing"))]
pub fn stand_in(agent: &ureq::Agent) -> Sent {
    agent.get(URL).header("Authorization", "Bearer t").call()
}

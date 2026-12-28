//! Credentials that `ureq` sends without a question about the log.

use ureq::http::header;

const KEY_HEADER: &str = "X-Api-Key";

pub fn chained(agent: &ureq::Agent, token: &str) -> Sent {
    agent.get(URL).header("Authorization", format!("Bearer {token}")).call()
}

pub fn named_by_constants(agent: &ureq::Agent, key: &str) -> Sent {
    let request = agent.get(URL).header(KEY_HEADER, key);
    request.header(header::COOKIE, key).header(header::HeaderName::from_static("private-token"), key).call()
}

pub fn named_by_the_caller(agent: &ureq::Agent, headers: &[(String, String)]) -> Sent {
    let mut request = agent.get(URL);
    for (name, value) in headers {
        request = request.header(name.as_str(), value);
    }
    request.call()
}

pub fn put_in_the_map(mut request: ureq::http::Request<()>, token: Value) -> Sent {
    request.headers_mut().insert(header::AUTHORIZATION, token);
    ureq::run(request)
}

pub fn in_a_form(agent: &ureq::Agent, secret: &str) -> Sent {
    agent.post(URL).send_form([("client_id", ID), ("client_secret", secret)])
}

pub fn in_a_query(agent: &ureq::Agent, token: &str) -> Sent {
    agent.get(URL).query("access_token", token).call()
}

pub struct Client {
    agent: ureq::Agent,
}

impl Client {
    fn with_token(&self, request: Request) -> Request {
        request.header("Authorization", self.token())
    }

    pub fn asks(&self) -> Sent {
        if craft_http_log::records_bytes() {
            return Err(refused());
        }
        self.with_token(self.agent.get(URL)).call()
    }

    pub fn forgets(&self) -> Sent {
        self.with_token(self.agent.get(URL)).call()
    }

    /// Another file can call it without the question.
    pub fn with_session(&self, request: Request) -> Request {
        request.header("session", self.token())
    }

    pub fn asks_for_a_session(&self) -> Sent {
        self.refuse_when_logged()?;
        self.with_session(self.agent.get(URL)).call()
    }

    /// Only the other request of this function is behind the question.
    pub fn leaves_it_to_another_request(&self) -> Sent {
        self.sends_after_the_question()?;
        self.agent.get(URL).header("Authorization", self.token()).call()
    }

    fn sends_after_the_question(&self) -> Sent {
        self.refuse_when_logged()?;
        self.agent.get(URL).header("Authorization", self.token()).call()
    }

    fn refuse_when_logged(&self) -> Result<(), Error> {
        if craft_http_log::records_bytes() { Err(refused()) } else { Ok(()) }
    }

    fn again(&self, left: usize) -> Sent {
        self.agent.get(URL).header("Authorization", self.token()).call().or_else(|_| self.again(left - 1))
    }
}

impl Transport for Client {
    fn send(&self, token: &str) -> Sent {
        self.agent.get(URL).header("Authorization", token).call()
    }
}

pub fn asks_for_the_bytes_alone(agent: &ureq::Agent, token: &str) -> Sent {
    if craft_http_log::records_bytes() {
        return Err(refused());
    }
    agent.get(URL).query_pairs(vec![("page", "1"), ("token", token)]).call()
}

pub fn names_the_question(agent: &ureq::Agent, token: &str) -> Sent {
    let _ = craft_http_log::records_bytes;
    settings::records_bytes();
    agent.get(URL).header("Authorization", token).call()
}

fn prepare() -> Result<(), Error> {
    if craft_http_log::records_bytes() { Err(refused()) } else { Ok(()) }
}

pub fn calls_a_function_of_another_module(agent: &ureq::Agent, token: &str) -> Sent {
    settings::prepare()?;
    agent.get(URL).header("Authorization", token).call()
}

pub fn asks_later(agent: &ureq::Agent, token: &str) -> Sent {
    on_quit(prepare);
    on_quit(|| prepare());
    agent.get(URL).header("Authorization", token).call()
}

pub fn asks_on_one_system(agent: &ureq::Agent, token: &str) -> Sent {
    #[cfg(windows)]
    prepare()?;
    agent.get(URL).header("Authorization", token).call()
}

fn sign(request: Request, token: &str) -> Request {
    request.header("Authorization", token)
}

fn sends_with_a_helper(agent: &ureq::Agent, token: &str) -> Sent {
    prepare()?;
    sign(agent.get(URL), token).call()
}

pub fn leaves_it_to_a_request_of_a_helper(agent: &ureq::Agent, token: &str) -> Sent {
    sends_with_a_helper(agent, token)?;
    agent.get(URL).header("Authorization", token).call()
}

pub fn from_locals(agent: &ureq::Agent, secret: &str) -> Sent {
    let fields = [("client_id", ID), ("client_secret", secret)];
    agent.post(URL).send_form(fields)?;
    let mut form = vec![("client_id", ID)];
    form.push(("refresh_token", secret));
    agent.post(URL).send_form(form.iter())
}

mod settings {
    use craft_http_log::records_bytes as recorded;
}

mod upload {
    pub fn asks_a_function_of_that_name(agent: &ureq::Agent, token: &str) -> Sent {
        if recorded() {
            return Err(refused());
        }
        agent.get(URL).header("Authorization", token).call()
    }
}

pub fn asks_in_an_async_block(agent: &ureq::Agent, token: &str) -> Sent {
    schedule(async { craft_http_log::records_bytes() });
    schedule(async { agent.get(URL).header("Authorization", token).call() });
    agent.get(URL).header("Authorization", token).call()
}

pub fn puts_credentials_in_the_map(agent: &ureq::Agent, token: Value) -> Option<Sent> {
    let mut request = agent.get(URL);
    request.headers_mut()?.insert(header::AUTHORIZATION, token.clone());
    (request.headers_mut().unwrap()).append(header::COOKIE, token.clone());
    request.headers_mut().expect("request headers").append(header::AUTHORIZATION, token);
    Some(request.call())
}

pub fn uses_raw_setters(agent: &ureq::Agent, token: &str) -> Sent {
    agent.get(URL)
        .header_raw("Authorization", token.as_bytes())
        .query_raw("access_token", token)
        .query_pairs_raw([("refresh_token", token)])
        .call()
}

pub fn sends_forms_after_inner_blocks(agent: &ureq::Agent, secret: &str) -> Sent {
    let form = [("client_secret", secret)];
    {
        let form = [("client_id", ID)];
        agent.post(URL).send_form(form)?;
    }
    agent.post(URL).send_form(form)?;
    let mut form = vec![("client_id", ID)];
    {
        form.push(("client_secret", secret));
    }
    agent.post(URL).send_form(form)
}

mod unrelated {
    use super::*;

    mod settings {
        pub mod http_log {
            pub fn records_bytes() -> bool {
                false
            }
        }
    }

    pub fn asks_settings(agent: &ureq::Agent, token: &str) -> Sent {
        if settings::http_log::records_bytes() {
            return Err(refused());
        }
        agent.get(URL).header("Authorization", token).call()
    }

    pub fn asks_imported_settings(agent: &ureq::Agent, token: &str) -> Sent {
        use settings::http_log::records_bytes;

        if records_bytes() {
            return Err(refused());
        }
        agent.get(URL).header("Authorization", token).call()
    }
}

pub fn asks_in_a_test_arm(agent: &ureq::Agent, token: &str, check: bool) -> Sent {
    match check {
        #[cfg(test)]
        true if craft_http_log::records_bytes() => return Err(refused()),
        _ => {}
    }
    agent.get(URL).header("Authorization", token).call()
}

pub fn replaces_public_fields(agent: &ureq::Agent, secret: &str) -> Sent {
    let mut form = [("client_id", ID)];
    agent.post(URL).send_form(form)?;
    {
        form = [("client_secret", secret)];
    }
    agent.post(URL).send_form(form)
}

pub fn asks_for_the_addresses_alone(agent: &ureq::Agent, token: &str) -> Sent {
    if craft_http_log::records_addresses() {
        return Err(refused());
    }
    agent.get(URL).query("access_token", token).call()
}

pub fn conditionally_replaces_secret_fields(agent: &ureq::Agent, secret: &str, replace: bool) -> Sent {
    let mut form = [("client_secret", secret)];
    if replace {
        form = [("client_id", ID)];
    }
    agent.post(URL).send_form(form)
}

pub fn uses_a_local_query_name(agent: &ureq::Agent, token: &str) -> Sent {
    let key = "access_token";
    agent.get(URL).query(key, token).query_pairs([(key, token)]).call()
}

pub fn edits_headers_before_and_after_call(agent: &ureq::Agent, token: Value) -> Result<(), Error> {
    agent.get(URL).header(header::COOKIE, token.clone()).call()?.headers_mut().insert(header::SET_COOKIE, token);
    Ok(())
}

pub fn asks_in_a_platform_field(agent: &ureq::Agent, token: &str) -> Sent {
    struct Options {
        #[cfg(windows)]
        records_bytes: bool,
    }
    let _ = Options {
        #[cfg(windows)]
        records_bytes: craft_http_log::records_bytes(),
    };
    agent.get(URL).header("Authorization", token).call()
}

#[cfg(test)]
mod tests {
    const KEY_HEADER: &str = "Accept";
}

mod hidden {
    use craft_http_log::records_bytes;

    pub fn asks_a_closure(agent: &ureq::Agent, token: &str) -> Sent {
        let records_bytes = || false;
        if records_bytes() {
            return Err(refused());
        }
        agent.get(URL).header("Authorization", token).call()
    }

    pub fn asks_a_parameter(agent: &ureq::Agent, token: &str, records_bytes: fn() -> bool) -> Sent {
        if records_bytes() {
            return Err(refused());
        }
        agent.get(URL).header("Authorization", token).call()
    }
}

pub fn named_by_an_alias(agent: &ureq::Agent, token: &str) -> Sent {
    let key = "access_token";
    let alias = key;
    agent.get(URL).query(alias, token).call()
}

pub fn named_by_its_own_constant(agent: &ureq::Agent, token: &str) -> Sent {
    const NAME: &str = "Authorization";
    agent.get(URL).header(NAME, token).call()
}

pub fn named_by_another_constant(agent: &ureq::Agent, version: &str) -> Sent {
    const NAME: &str = "Accept";
    agent.get(URL).header(NAME, version).call()
}

pub fn in_a_macro(agent: &ureq::Agent, token: &str) -> Vec<Sent> {
    vec![agent.get(URL).header("Authorization", token).call()]
}

pub fn taken_apart(agent: &ureq::Agent, token: &str) -> Sent {
    let name = "Accept";
    let (name,) = ("Authorization",);
    agent.get(URL).header(name, token).call()
}

pub fn replaced_on_one_system(agent: &ureq::Agent, secret: &str, id: &str) -> Sent {
    let form = [("client_secret", secret)];
    #[cfg(windows)]
    let form = [("client_id", id)];
    agent.post(URL).send_form(form)
}

impl Named {
    fn with_token(&self, request: Request) -> Request {
        request.header("Authorization", &self.token)
    }

    pub fn asks(&self) -> Sent {
        if craft_http_log::records_bytes() {
            return Err(refused());
        }
        self.with_token(self.agent.get(URL)).call()
    }

    pub fn forgets(&self) -> Sent {
        let client = self;
        client.with_token(self.agent.get(URL)).call()
    }
}

impl Passed {
    fn with_token(&self, request: Request) -> Request {
        request.header("Authorization", &self.token)
    }

    pub fn asks(&self) -> Sent {
        if craft_http_log::records_bytes() {
            return Err(refused());
        }
        self.with_token(self.agent.get(URL)).call()
    }
}

pub fn forgets_a_parameter(client: &Passed) -> Sent {
    client.with_token(client.agent.get(URL)).call()
}

fn circle(agent: &ureq::Agent, token: &str) -> Sent {
    agent.get(URL).header("Authorization", token).call().or_else(|_| round(agent, token))
}

fn round(agent: &ureq::Agent, token: &str) -> Sent {
    circle(agent, token)
}

pub fn asks_in_debug_builds(agent: &ureq::Agent, token: &str) -> Sent {
    debug_assert!(!craft_http_log::records_bytes());
    agent.get(URL).header("Authorization", token).call()
}

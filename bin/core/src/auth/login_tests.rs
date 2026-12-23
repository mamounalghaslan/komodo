//! Logging in through Core's own routes, with the accounts a database
//! from before v3 can hold.

use std::net::SocketAddr;

use database::bson::Document;
use mogh_auth_server::RequestAuthentication;
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use super::*;
use crate::{
  connection::server::tests::Logged, state::init_test_db_client,
};

const PASSWORD: &str = "the-right-password";

/// Core's routes on a port of their own, over an empty database.
struct Core {
  addr: SocketAddr,
  http: reqwest::Client,
  server: JoinHandle<()>,
}

impl Drop for Core {
  fn drop(&mut self) {
    self.server.abort();
  }
}

impl Core {
  /// Every ignored test runs in a process of its own, so the settings
  /// are its own too: the limit of the wrong logins is off.
  async fn start(name: &str) -> Core {
    // Safety: the test is alone in its process, on one thread, and
    // nothing has read the config yet.
    unsafe {
      std::env::set_var("KOMODO_AUTH_RATE_LIMIT_DISABLED", "true");
    }
    init_test_db_client(name).await;
    let listener =
      tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = crate::api::app()
      .into_make_service_with_connect_info::<SocketAddr>();
    let server = tokio::spawn(async move {
      axum::serve(listener, app).await.unwrap();
    });
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    Core { addr, http, server }
  }

  async fn send(
    &self,
    request: reqwest::RequestBuilder,
  ) -> (u16, Value) {
    let res = request.send().await.unwrap();
    let status = res.status().as_u16();
    (status, res.json().await.unwrap_or_default())
  }

  async fn post(&self, path: &str, body: Value) -> (u16, Value) {
    let url = format!("http://{}{path}", self.addr);
    self.send(self.http.post(url).json(&body)).await
  }

  async fn log_in(
    &self,
    username: &str,
    password: &str,
  ) -> (u16, Value) {
    let body = json!({ "username": username, "password": password });
    self.post("/auth/login/LoginLocalUser", body).await
  }

  /// The token of a login which has to go through.
  async fn token(&self, username: &str) -> String {
    let (status, body) = self.log_in(username, PASSWORD).await;
    assert_eq!(status, 200, "{username}: {body}");
    body["data"]["jwt"].as_str().unwrap().to_string()
  }

  /// `/user` with these headers.
  async fn user(&self, headers: &[(&str, &str)]) -> (u16, Value) {
    let mut request =
      self.http.get(format!("http://{}/user", self.addr));
    for (name, value) in headers {
      request = request.header(*name, *value);
    }
    self.send(request).await
  }

  async fn user_of(&self, token: &str) -> (u16, Value) {
    let bearer = format!("Bearer {token}");
    self.user(&[("authorization", &bearer)]).await
  }
}

/// A token Core issued to the account when it could still log in.
fn old_token(user_id: &str) -> String {
  KomodoAuthImpl
    .jwt_provider()
    .encode_sub(user_id)
    .unwrap()
    .jwt
}

fn local() -> Document {
  let password = database::hash_password(PASSWORD).unwrap();
  doc! { "type": "Local", "data": { "password": password } }
}

fn external() -> Document {
  let data = doc! { "provider_id": "github", "external_id": "7" };
  doc! { "type": "External", "data": data }
}

/// Stores an account as Komodo 2.4 did, and gives its id.
async fn store(
  username: &str,
  config: Document,
  fields: Document,
) -> String {
  let id = ObjectId::new();
  let mut user = doc! {
    "_id": id,
    "username": username,
    "enabled": true,
    "super_admin": false,
    "admin": false,
    "create_server_permissions": true,
    "config": config,
    "linked_logins": {},
    "all": {},
    "updated_at": 1_i64,
  };
  user.extend(fields);
  let users = db_client().users.clone_with_type::<Document>();
  users.insert_one(user).await.unwrap();
  id.to_hex()
}

async fn disable(user_id: &str) {
  let update = doc! { "$set": { "enabled": false } };
  update_one_by_id(&db_client().users, user_id, update, None)
    .await
    .unwrap();
}

/// The accounts of an old database besides the super admin: what an
/// admin could do changes nothing, nor does a token from before.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn only_the_super_admin_logs_in() {
  let core = Core::start("only_the_super_admin_logs_in").await;
  let owner = doc! { "super_admin": true, "admin": true };
  let owner = store("owner", local(), owner).await;
  let off =
    doc! { "enabled": false, "super_admin": true, "admin": true };
  let others = [
    (
      "admin",
      store("admin", local(), doc! { "admin": true }).await,
    ),
    ("user", store("user", local(), doc! {}).await),
    ("off", store("off", local(), off).await),
  ];
  let token = core.token("owner").await;
  let (status, user) = core.user_of(&token).await;
  assert_eq!((status, &user["username"]), (200, &json!("owner")));
  assert!(!user.to_string().contains("$2"), "{user}");
  for (username, id) in &others {
    let (status, body) = core.log_in(username, PASSWORD).await;
    assert_eq!(status, 401, "{username}: {body}");
    let token = old_token(id);
    assert_eq!(core.user_of(&token).await.0, 401, "{username}");
    // The websocket's login, and its checks while it is open.
    let jwt = RequestAuthentication::Jwt(token);
    let session = resolve_session(jwt.clone()).unwrap();
    let e = check_open_session(&session).await.unwrap_err();
    assert_eq!(e.status, StatusCode::UNAUTHORIZED);
    assert!(authenticate_session(jwt).await.is_err());
  }

  // The open connections of the super admin end with the account.
  let jwt = RequestAuthentication::Jwt(token.clone());
  let (_, session) = authenticate_session(jwt).await.unwrap();
  check_open_session(&session).await.unwrap();
  // Not refused, only not told.
  let set_admin = async |admin: database::bson::Bson| {
    let update = doc! { "$set": { "admin": admin } };
    update_one_by_id(&db_client().users, &owner, update, None)
      .await
      .unwrap();
  };
  set_admin("unreadable".into()).await;
  let e = check_open_session(&session).await.unwrap_err();
  assert_eq!(e.status, StatusCode::INTERNAL_SERVER_ERROR);
  set_admin(true.into()).await;
  check_open_session(&session).await.unwrap();
  disable(&owner).await;
  let e = check_open_session(&session).await.unwrap_err();
  assert_eq!(e.status, StatusCode::UNAUTHORIZED);
  assert_eq!(core.user_of(&token).await.0, 401);
}

#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn without_a_super_admin_an_enabled_admin_logs_in() {
  let core =
    Core::start("without_a_super_admin_an_enabled_admin").await;
  let admin = doc! { "admin": true };
  store("admin", local(), admin.clone()).await;
  let off = doc! { "enabled": false, "admin": true };
  store("off", local(), off).await;
  store("user", local(), doc! {}).await;
  let mut machine = admin.clone();
  machine.insert("super_admin", true);
  let config = doc! { "type": "Service", "data": {
    "description": "",
  } };
  store("machine", config, machine).await;

  let token = core.token("admin").await;
  assert_eq!(core.user_of(&token).await.0, 200);
  for username in ["off", "user", "machine"] {
    let (status, body) = core.log_in(username, PASSWORD).await;
    assert_eq!(status, 401, "{username}: {body}");
  }

  // With a super admin again, also one without a password yet, the
  // admin's login ends.
  let owner = doc! { "super_admin": true, "admin": true };
  store("owner", external(), owner).await;
  assert_eq!(core.user_of(&token).await.0, 401);
  assert_eq!(core.log_in("admin", PASSWORD).await.0, 401);
}

/// An old install can still have the setting which switched the login
/// with a password off, in its config file and its environment.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn an_old_local_auth_setting_locks_nobody_out() {
  let file = std::env::temp_dir()
    .join(format!("{}.config.toml", ObjectId::new()));
  std::fs::write(
    &file,
    "title = \"Old install\"\nlocal_auth = false\n",
  )
  .unwrap();
  // Safety: as in [Core::start].
  unsafe {
    std::env::set_var("KOMODO_CONFIG_PATHS", &file);
    std::env::set_var("KOMODO_LOCAL_AUTH", "false");
  }
  let core = Core::start("an_old_local_auth_setting").await;
  assert_eq!(core_config().title, "Old install");
  std::fs::remove_file(&file).unwrap();
  accounts::check_on_startup().await.unwrap();

  let (_, options) =
    core.post("/auth/login/GetLoginOptions", json!({})).await;
  assert_eq!(options["local"], true, "{options}");
  assert_eq!(options["registration_disabled"], false, "{options}");
  let body = json!({ "username": "first", "password": PASSWORD });
  let (status, body) =
    core.post("/auth/login/SignUpLocalUser", body).await;
  assert_eq!(status, 200, "{body}");
  let token = core.token("first").await;
  assert_eq!(core.user_of(&token).await.0, 200);
}

/// The 2FA of the admin was encrypted with a key which is gone. Only
/// who has the password learns there is one, and nobody gets in
/// without it.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn an_unreadable_second_factor_shows_and_opens_nothing() {
  crate::encryption::init_test_keys();
  let core = Core::start("an_unreadable_second_factor").await;
  let owner = doc! { "super_admin": true, "admin": true };
  let id = store("owner", local(), owner).await;
  let users = db_client().users.clone_with_type::<Document>();
  let set = async |set: Document| {
    let id = ObjectId::from_str(&id).unwrap();
    users
      .update_one(doc! { "_id": id }, doc! { "$set": set })
      .await
      .unwrap();
  };
  let unknown = core.log_in("nobody", PASSWORD).await;
  assert_eq!(unknown.0, 401);
  let errors = Logged::at(tracing::Level::ERROR);
  let _logged = tracing::subscriber::set_default(errors.clone());
  // Encrypted for another account, which reads as another key does.
  let totp = encryption::seal("x", USER_TOTP_SECRET, "x").unwrap();
  let passkey = encryption::seal("x", USER_PASSKEY, "x").unwrap();
  for (kind, totp, passkey) in [
    ("totp", totp, String::new()),
    ("passkey", String::new(), passkey),
  ] {
    set(doc! {
      "totp": { "secret": totp, "confirmed_at": 1_i64, "recovery_codes": [] },
      "passkey": { "passkey": passkey, "created_at": 1_i64 },
    })
    .await;
    let wrong = core.log_in("owner", "not-the-password").await;
    assert_eq!(wrong, unknown, "{kind}");

    let body = json!({ "username": "owner", "password": PASSWORD });
    let res = core
      .http
      .post(format!("http://{}/auth/login/LoginLocalUser", core.addr))
      .json(&body)
      .send()
      .await
      .unwrap();
    assert_eq!(res.status().as_u16(), 200, "{kind}");
    let cookie =
      res.headers()["set-cookie"].to_str().unwrap().to_string();
    let cookie = cookie.split(';').next().unwrap();
    let body = res.json::<Value>().await.unwrap();
    assert_eq!(body["type"], "Totp", "{kind}: {body}");
    assert!(!body.to_string().contains("jwt"), "{kind}: {body}");
    errors.take();
    for step in ["CompleteTotpLogin", "CompleteTotpRecoveryLogin"] {
      let request = core
        .http
        .post(format!("http://{}/auth/login/{step}", core.addr))
        .header("cookie", cookie)
        .json(&json!({ "code": "000000" }));
      let (status, body) = core.send(request).await;
      assert_eq!(status, 500, "{kind} {step}: {body}");
      let text = body.to_string();
      assert!(!text.contains("owner"), "{kind} {step}: {text}");
      assert!(!text.contains("clear-2fa"), "{kind} {step}: {text}");
      let logged = errors.take();
      assert!(
        logged.iter().any(|line| line.contains("core clear-2fa")),
        "{kind} {step}: {logged:?}"
      );
    }
  }

  // What the command does.
  set(doc! {
    "totp": { "secret": "", "confirmed_at": 0_i64, "recovery_codes": [] },
    "passkey": { "passkey": null, "created_at": 0_i64 },
  })
  .await;
  let token = core.token("owner").await;
  assert_eq!(core.user_of(&token).await.0, 200);
}

/// The stored admin doesn't read as a User at all. As with a second
/// factor which can't be read: only who has the password learns that
/// something is wrong, and nobody gets in.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn an_unreadable_admin_shows_and_opens_nothing() {
  let core = Core::start("an_unreadable_admin").await;
  let owner = doc! { "super_admin": true, "admin": true };
  let id = store("owner", local(), owner).await;
  let before = core.token("owner").await;
  let users = db_client().users.clone_with_type::<Document>();
  let set = async |set: Document| {
    let id = ObjectId::from_str(&id).unwrap();
    users
      .update_one(doc! { "_id": id }, doc! { "$set": set })
      .await
      .unwrap();
  };
  let unknown = core.log_in("nobody", PASSWORD).await;
  assert_eq!(unknown.0, 401);
  let errors = Logged::at(tracing::Level::ERROR);
  let _logged = tracing::subscriber::set_default(errors.clone());
  for (broken, way_out) in [
    (doc! { "totp": "x" }, "core clear-2fa"),
    (
      doc! { "totp": { "secret": "", "confirmed_at": 0_i64, "recovery_codes": [] }, "updated_at": "x" },
      "collection 'User'",
    ),
  ] {
    set(broken).await;
    errors.take();
    let logged = |step: &str| {
      let logged = errors.take();
      assert!(
        logged.iter().any(|line| {
          line.contains("'owner'") && line.contains(way_out)
        }),
        "{step}: {logged:?}"
      );
      assert!(
        !logged.iter().any(|line| line.contains("$2")),
        "{step}: {logged:?}"
      );
    };
    assert_eq!(
      core.log_in("owner", "not-the-password").await,
      unknown
    );
    logged("wrong password");

    let body = json!({ "username": "owner", "password": PASSWORD });
    let res = core
      .http
      .post(format!("http://{}/auth/login/LoginLocalUser", core.addr))
      .json(&body)
      .send()
      .await
      .unwrap();
    assert_eq!(res.status().as_u16(), 200);
    let cookie =
      res.headers()["set-cookie"].to_str().unwrap().to_string();
    let cookie = cookie.split(';').next().unwrap();
    let body = res.json::<Value>().await.unwrap();
    assert_eq!(body["type"], "Totp", "{body}");
    assert!(!body.to_string().contains("jwt"), "{body}");
    logged("password");
    for step in ["CompleteTotpLogin", "CompleteTotpRecoveryLogin"] {
      let request = core
        .http
        .post(format!("http://{}/auth/login/{step}", core.addr))
        .header("cookie", cookie)
        .json(&json!({ "code": "000000" }));
      let (status, body) = core.send(request).await;
      assert_eq!(status, 500, "{step}: {body}");
      assert!(!body.to_string().contains("owner"), "{step}: {body}");
      logged(step);
    }
    // Nor does a login from before.
    let (status, body) = core.user_of(&before).await;
    assert_eq!(status, 500, "{body}");
    assert!(!body.to_string().contains("owner"), "{body}");
    logged("session");
  }

  // Corrected, as the log says.
  set(doc! { "updated_at": 1_i64 }).await;
  core.token("owner").await;
  assert_eq!(core.user_of(&before).await.0, 200);
}

/// Nothing in the answer tells which account exists, or whose
/// password was right.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn a_non_admin_with_the_right_password_is_refused() {
  let core = Core::start("a_non_admin_with_the_right_password").await;
  let owner = doc! { "super_admin": true, "admin": true };
  store("owner", local(), owner.clone()).await;
  store("user", local(), doc! {}).await;
  store("external", external(), owner).await;
  // From before 2.4, which this version can't read.
  let github =
    doc! { "type": "Github", "data": { "github_id": "7" } };
  store("github", github, doc! { "updated_at": 1.5 }).await;

  let wrong = core.log_in("owner", "not-the-password").await;
  assert_eq!(wrong.0, 401);
  assert_eq!(wrong.1["error"], "Invalid login credentials");
  for (username, password) in [
    ("user", PASSWORD),
    ("user", "not-the-password"),
    ("external", PASSWORD),
    ("github", PASSWORD),
    ("nobody", PASSWORD),
  ] {
    assert_eq!(
      core.log_in(username, password).await,
      wrong,
      "{username}"
    );
  }

  // Nor does a sign up tell, though the startup query hasn't shown
  // that there are accounts.
  let sign_up = async |username: &str| {
    let body = json!({ "username": username, "password": PASSWORD });
    core.post("/auth/login/SignUpLocalUser", body).await
  };
  let refused = sign_up("user").await;
  assert_eq!(refused.0, 401, "{refused:?}");
  assert_eq!(sign_up("nobody").await, refused);

  // The account isn't even given to the auth server with a password.
  let found = accounts::find_by_username("user").await;
  let user = login_user(found).await.unwrap().unwrap();
  assert!(user.hashed_password().is_none());
}

/// The api keys and login providers of 2.4 are still stored, and
/// nobody gets in with them.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn api_keys_and_external_logins_are_refused() {
  let core = Core::start("api_keys_and_external_logins").await;
  let mut owner = doc! { "super_admin": true, "admin": true };
  // It was linked to the account, which has a password too.
  let linked = doc! {
    "provider_id": "github",
    "external_id": "7",
    "username": "owner",
    "linked_at": 1_i64,
  };
  owner.insert("external_logins", vec![linked]);
  let id = store("owner", local(), owner).await;
  let db = &db_client().db;
  let secret = database::hash_password("S_old_S").unwrap();
  let api_key = doc! {
    "key": "K_old_K",
    "secret": secret,
    "user_id": &id,
    "name": "script",
    "created_at": 1_i64,
    "expires": 0_i64,
  };
  db.collection("ApiKey").insert_one(api_key).await.unwrap();
  let provider = doc! {
    "name": "Github",
    "enabled": true,
    "registration_enabled": true,
    "config": { "type": "Github", "params": {
      "client_id": "app",
      "client_secret": "secret",
    } },
  };
  db.collection("LoginProvider")
    .insert_one(provider)
    .await
    .unwrap();

  let (status, body) = core
    .user(&[("x-api-key", "K_old_K"), ("x-api-secret", "S_old_S")])
    .await;
  assert_eq!(status, 401, "{body}");
  // The same as for a key which never was.
  assert_eq!(
    core
      .user(&[("x-api-key", "K_x_K"), ("x-api-secret", "S_x_S")])
      .await,
    (status, body)
  );

  let (status, options) =
    core.post("/auth/login/GetLoginOptions", json!({})).await;
  assert_eq!(status, 200, "{options}");
  assert_eq!(options["local"], true, "{options}");
  assert_eq!(options["providers"], json!([]), "{options}");
  let no_redirects = reqwest::Client::builder()
    .no_proxy()
    .redirect(reqwest::redirect::Policy::none())
    .build()
    .unwrap();
  for provider in ["github", "google", "oidc", "Github"] {
    for step in ["login", "callback?code=1&state=2"] {
      let url =
        format!("http://{}/auth/{provider}/{step}", core.addr);
      let res = no_redirects.get(&url).send().await.unwrap();
      let to = res.headers().get("location").cloned();
      // At most back to the login page with an error.
      assert!(
        !res.status().is_success()
          && to.as_ref().is_none_or(|to| {
            let to = to.to_str().unwrap();
            !to.contains("client_id") && to.contains("error")
          }),
        "{url}: {} {to:?}",
        res.status()
      );
    }
  }
  // A token of the provider, as far as it can be told unverified.
  let encode = |json: Value| {
    data_encoding::BASE64URL_NOPAD.encode(json.to_string().as_bytes())
  };
  let subject_token = format!(
    "{}.{}.{}",
    encode(json!({ "alg": "RS256", "typ": "JWT" })),
    encode(json!({
      "iss": "https://github.com",
      "aud": "app",
      "sub": "7",
      "exp": unix_seconds() + 600,
    })),
    encode(json!("signature")),
  );
  let request = core
    .http
    .post(format!("http://{}/auth/token", core.addr))
    .form(&[
      (
        "grant_type",
        "urn:ietf:params:oauth:grant-type:token-exchange",
      ),
      ("subject_token", &subject_token),
      (
        "subject_token_type",
        "urn:ietf:params:oauth:token-type:id_token",
      ),
    ]);
  let (status, body) = core.send(request).await;
  assert_eq!(status, 400, "{body}");
  assert_eq!(body["error"], "invalid_grant", "{body}");

  // Nor does a login make a new key.
  let token = core.token("owner").await;
  let request = core
    .http
    .post(format!("http://{}/auth/manage/CreateApiKey", core.addr))
    .bearer_auth(&token)
    .json(&json!({ "name": "new", "expires": 0 }));
  let (status, body) = core.send(request).await;
  assert_eq!(status, 400, "{body}");
  let keys = db.collection::<Document>("ApiKey");
  assert_eq!(keys.count_documents(doc! {}).await.unwrap(), 1);
}

/// The admin only ever used GitHub: Core says at every start how to
/// get in, and following it works.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn no_usable_password_is_logged_with_the_command() {
  let core = Core::start("no_usable_password_is_logged").await;
  let owner = doc! { "super_admin": true, "admin": true };
  store("owner", external(), owner).await;
  store("admin", local(), doc! { "admin": true }).await;
  let warnings = Logged::at(tracing::Level::WARN);
  let _logged = tracing::subscriber::set_default(warnings.clone());
  for start in 1..=2 {
    accounts::check_on_startup().await.unwrap();
    let logged = warnings.take();
    assert!(
      logged.iter().any(|line| line.contains("core set-password")),
      "start {start}: {logged:?}"
    );
  }
  assert_eq!(core.log_in("owner", PASSWORD).await.0, 401);

  // What the command does.
  db_client()
    .set_user_password_by_username("owner", PASSWORD)
    .await
    .unwrap();
  accounts::check_on_startup().await.unwrap();
  let logged = warnings.take();
  assert!(
    !logged.iter().any(|line| line.contains("Nobody can log in")),
    "{logged:?}"
  );
  // It ends the sessions up to the current second.
  tokio::time::sleep(Duration::from_millis(1100)).await;
  let token = core.token("owner").await;
  assert_eq!(core.user_of(&token).await.0, 200);
}

/// Someone changing the password or 2FA because a token leaked
/// expects it to stop working. The login which made the change stays.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn credential_changes_end_the_other_sessions() {
  let core = Core::start("credential_changes_end_sessions").await;
  let owner = doc! { "super_admin": true, "admin": true };
  let id = store("owner", local(), owner).await;
  for change in [
    CredentialChange::Password,
    CredentialChange::TotpEnrolled,
    CredentialChange::TotpUnenrolled,
    CredentialChange::PasskeyEnrolled,
    CredentialChange::PasskeyUnenrolled,
  ] {
    let name = format!("{change:?}");
    // Logins of the same second can go on after the last change.
    let update = doc! { "$unset": { "sessions": "" } };
    update_one_by_id(&db_client().users, &id, update, None)
      .await
      .unwrap();
    let other = core.token("owner").await;
    let current = core.token("owner").await;
    assert_ne!(other, current);
    assert_eq!(core.user_of(&other).await.0, 200, "{name}");
    KomodoAuthImpl
      .credentials_changed(id.clone(), change, Some(current.clone()))
      .await
      .unwrap();
    assert_eq!(core.user_of(&other).await.0, 401, "{name}");
    assert_eq!(core.user_of(&current).await.0, 200, "{name}");
  }
}

/// The first account is the admin. Whatever the login page thinks, no
/// other signs up.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn sign_up_is_refused_once_an_admin_exists() {
  let core = Core::start("sign_up_is_refused").await;
  // Until the database was asked, there may be an account.
  assert!(KomodoAuthImpl.local_registration_disabled());
  let warnings = Logged::at(tracing::Level::WARN);
  let _logged = tracing::subscriber::set_default(warnings.clone());
  let first_one_wins = || {
    let logged = warnings.take();
    logged.iter().any(|line| {
      line.contains("whoever opens the page first")
        && line.contains("KOMODO_INIT_ADMIN_USERNAME")
    })
  };
  crate::startup::ensure_init_admin(core_config()).await;
  accounts::check_on_startup().await.unwrap();
  assert!(first_one_wins());
  assert!(!KomodoAuthImpl.local_registration_disabled());
  let sign_up = async |username: &str| {
    let body = json!({ "username": username, "password": PASSWORD });
    core.post("/auth/login/SignUpLocalUser", body).await
  };
  // Two at once: one of them is first.
  let (one, two) = tokio::join!(sign_up("one"), sign_up("two"));
  let (first, late) = if one.0 == 200 {
    ("one", two)
  } else {
    assert_eq!(two.0, 200, "{one:?} {two:?}");
    ("two", one)
  };
  assert!(matches!(late.0, 401 | 403), "{late:?}");
  let (user, log_in) =
    accounts::find_by_username(first).await.unwrap().unwrap();
  assert!(user.enabled && user.admin && user.super_admin);
  assert_eq!(log_in, LogIn::Yes);
  core.token(first).await;

  assert!(KomodoAuthImpl.local_registration_disabled());
  let (status, body) = sign_up("three").await;
  assert_eq!(status, 401, "{body}");
  let users = &db_client().users;
  assert_eq!(users.count_documents(doc! {}).await.unwrap(), 1);
  accounts::check_on_startup().await.unwrap();
  assert!(!first_one_wins());
}

/// The config names the admin, and Core can't create that one: a
/// stranger who opens the page doesn't become the admin instead.
#[tokio::test]
#[ignore = "needs a throwaway MongoDB at KOMODO_TEST_MONGO_URI"]
async fn nobody_signs_up_when_the_config_names_the_admin() {
  // Safety: as in [Core::start].
  unsafe {
    std::env::set_var("KOMODO_INIT_ADMIN_USERNAME", "owner");
    std::env::set_var("KOMODO_INIT_ADMIN_PASSWORD", "short");
  }
  let core = Core::start("the_config_names_the_admin").await;
  let logged = Logged::at(tracing::Level::ERROR);
  let _logged = tracing::subscriber::set_default(logged.clone());
  let users = &db_client().users;
  for start in 1..=2 {
    crate::startup::ensure_init_admin(core_config()).await;
    accounts::check_on_startup().await.unwrap();
    let errors = logged.take();
    assert!(
      errors.iter().any(|line| {
        line.contains("'owner'")
          && line.contains("KOMODO_INIT_ADMIN_PASSWORD")
          && line.contains("Failed to validate password")
      }),
      "start {start}: {errors:?}"
    );
    let (_, options) =
      core.post("/auth/login/GetLoginOptions", json!({})).await;
    assert_eq!(options["registration_disabled"], true, "{options}");
    for username in ["stranger", "owner"] {
      let body =
        json!({ "username": username, "password": PASSWORD });
      let (status, body) =
        core.post("/auth/login/SignUpLocalUser", body).await;
      assert_eq!(status, 401, "{username}: {body}");
    }
    assert_eq!(users.count_documents(doc! {}).await.unwrap(), 0);
  }

  // The password corrected.
  let mut config = core_config().clone();
  config.init_admin_password = PASSWORD.to_string();
  crate::startup::ensure_init_admin(&config).await;
  assert_eq!(logged.take(), Vec::<String>::new());
  let token = core.token("owner").await;
  let (status, user) = core.user_of(&token).await;
  assert_eq!((status, &user["super_admin"]), (200, &json!(true)));
  // The next start leaves it alone.
  crate::startup::ensure_init_admin(&config).await;
  assert_eq!(users.count_documents(doc! {}).await.unwrap(), 1);
}

use anyhow::Context;
use database::mungos::mongodb::bson::doc;
use komodo_client::{
  api::write::{CreateOnboardingKey, CreateOnboardingKeyResponse},
  entities::{komodo_timestamp, onboarding_key::OnboardingKey},
};
use mogh_pki::{EncodedKeyPair, PkiKind};
use mogh_resolver::Resolve;

use crate::{api::write::WriteArgs, state::db_client};

/// How long an onboarding key works, in milliseconds.
const ONBOARDING_KEY_LIFETIME: i64 = 24 * 60 * 60 * 1000;

impl Resolve<WriteArgs> for CreateOnboardingKey {
  #[instrument(
    "CreateOnboardingKey",
    skip_all,
    fields(
      operator = user.id,
      name = self.name,
    )
  )]
  async fn resolve(
    self,
    WriteArgs { user }: &WriteArgs,
  ) -> mogh_error::Result<CreateOnboardingKeyResponse> {
    // As `periphery key gen` makes one: it carries a post-quantum key
    // too, which an agent onboarding with it has to prove. So somebody
    // who broke the X25519 key alone can't onboard with it.
    let pair = EncodedKeyPair::generate(PkiKind::Mutual)?;
    let post_quantum = pair
      .hybrid_public_key(PkiKind::Mutual)?
      .post_quantum
      .map(|fingerprint| fingerprint.into_inner())
      .unwrap_or_default();
    let private_key = pair.private().to_string();
    let created_at = komodo_timestamp();
    let onboarding_key = OnboardingKey {
      public_key: pair.public.into_inner(),
      post_quantum,
      name: self.name,
      enabled: true,
      onboarded: Default::default(),
      created_at,
      expires: created_at + ONBOARDING_KEY_LIFETIME,
    };
    let db = db_client();
    // Create the key
    db.onboarding_keys
      .insert_one(&onboarding_key)
      .await
      .context(
        "Failed to create Server onboarding key on database",
      )?;
    let created = db
      .onboarding_keys
      .find_one(doc! { "public_key": &onboarding_key.public_key })
      .await
      .context("Failed to query database for Server onboarding keys")?
      .context(
        "No Server onboarding key found on database after create",
      )?;
    Ok(CreateOnboardingKeyResponse {
      private_key,
      created,
    })
  }
}

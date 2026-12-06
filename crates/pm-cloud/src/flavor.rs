/// Which Pentelic environment a build talks to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Flavor {
    /// `ai.pentelic.penmail`: api.pentelic.ai, `penmail://`.
    Production,
    /// `ai.pentelic.penmail.dev`: api-staging.pentelic.ai, `penmail-dev://`, WorkOS staging,
    /// Polar sandbox.
    Staging,
}

impl Flavor {
    /// The flavour this binary was built as (`--features staging` on pm-cloud, which the
    /// penmail binary's `dev` feature turns on).
    pub const fn current() -> Self {
        if cfg!(feature = "staging") { Self::Staging } else { Self::Production }
    }

    /// The cloud API origin, without `/v1`. `CLOUD_URL` overrides it.
    pub fn api_base(self) -> String {
        if let Ok(u) = std::env::var("CLOUD_URL")
            && !u.trim().is_empty()
        {
            return u.trim().trim_end_matches('/').to_owned();
        }
        self.default_api_base().to_owned()
    }

    pub const fn default_api_base(self) -> &'static str {
        match self {
            Self::Production => "https://api.pentelic.ai",
            Self::Staging => "https://api-staging.pentelic.ai",
        }
    }

    /// Where the browser sign-in starts. `PENTELIC_SITE_URL` overrides the origin.
    pub fn site_base(self) -> String {
        if let Ok(u) = std::env::var("PENTELIC_SITE_URL")
            && !u.trim().is_empty()
        {
            return u.trim().trim_end_matches('/').to_owned();
        }
        "https://pentelic.ai".to_owned()
    }

    /// The `client` parameter the site expects.
    pub const fn client_id(self) -> &'static str {
        match self {
            Self::Production => "penmail",
            Self::Staging => "penmail-dev",
        }
    }

    /// The URL scheme the site redirects back to (registered in Info.plist).
    pub const fn url_scheme(self) -> &'static str {
        match self {
            Self::Production => "penmail",
            Self::Staging => "penmail-dev",
        }
    }

    pub const fn bundle_id(self) -> &'static str {
        match self {
            Self::Production => "ai.pentelic.penmail",
            Self::Staging => "ai.pentelic.penmail.dev",
        }
    }

    /// A short name for Keychain items and logs.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Production => "production",
            Self::Staging => "staging",
        }
    }
}

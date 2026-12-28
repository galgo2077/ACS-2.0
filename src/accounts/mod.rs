//! Resolve an explicit account choice before opening a native client or server.

mod home;

use std::{path::Path, time::SystemTime};

use crate::contracts::{
    error::{AcsResult, Diagnostic, ErrorKind},
    session::{AccountRef, NativeInvocation, ProfileDigest, ServerScope, UserScope},
};

use home::PrivateDirectory;

/// A trusted registration for this supervisor's effective OS user.
pub struct AccountRegistration {
    pub alias: String,
    pub account_ref: AccountRef,
    pub profile_digest: ProfileDigest,
    /// Single directory name under the supervisor's private account root.
    pub home_name: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AccountMode {
    NativeIsolated,
    CodexSwitchProxy,
}

/// Redacted verifier outcome for exactly the supplied scope and home.
pub enum NativeAuthorization {
    Verified { valid_until: SystemTime },
    Missing,
    Expired,
    UnsupportedIsolation,
}

/// Trusted, read-only boundary for the owner grant and live native identity.
pub trait AccountAuthority {
    /// Verify the grant, account, effective profile and isolation of the native
    /// credential store for this launch. Never activate, copy or return credentials.
    fn verify(&self, scope: &ServerScope, home: &Path) -> NativeAuthorization;
}

/// Identity and canonical home pinned by the resolver for one server scope.
pub struct ResolvedIdentity<'a> {
    account: &'a RegisteredAccount,
}

impl ResolvedIdentity<'_> {
    pub fn scope(&self) -> &ServerScope {
        &self.account.scope
    }

    pub fn home(&self) -> &Path {
        self.account.home.path()
    }
}

/// Read-only selection for immediate use by a supervisor boundary.
pub struct AuthorizedInvocation<'a, 'invocation> {
    identity: ResolvedIdentity<'a>,
    invocation: &'invocation NativeInvocation,
}

impl AuthorizedInvocation<'_, '_> {
    pub fn identity(&self) -> &ResolvedIdentity<'_> {
        &self.identity
    }

    pub fn invocation(&self) -> &NativeInvocation {
        self.invocation
    }
}

struct RegisteredAccount {
    alias: String,
    scope: ServerScope,
    home: PrivateDirectory,
}

/// Own one immutable registry for the supervisor's lifetime.
pub struct AccountResolver<A> {
    root: PrivateDirectory,
    accounts: Vec<RegisteredAccount>,
    authority: A,
}

impl<A: AccountAuthority> AccountResolver<A> {
    /// The supervisor supplies the effective OS user's scope and UID, canonical
    /// root, and owner-managed registrations. This reads directory metadata only.
    pub fn new(
        root: &Path,
        owner_uid: u32,
        user_scope: UserScope,
        registrations: impl IntoIterator<Item = AccountRegistration>,
        authority: A,
    ) -> AcsResult<Self> {
        let root = PrivateDirectory::open(root, owner_uid)?;
        let mut accounts: Vec<RegisteredAccount> = Vec::new();
        for registration in registrations {
            if !valid_name(&registration.alias) || !valid_name(&registration.home_name) {
                return Err(error(
                    ErrorKind::Contract,
                    "Invalid account alias or home name",
                ));
            }
            if user_scope.0.trim().is_empty()
                || registration.account_ref.0.trim().is_empty()
                || registration.profile_digest.0.trim().is_empty()
            {
                return Err(error(ErrorKind::Contract, "Incomplete server scope"));
            }
            let scope = ServerScope {
                user_scope: user_scope.clone(),
                account_ref: registration.account_ref,
                profile_digest: registration.profile_digest,
            };
            let home =
                PrivateDirectory::open(&root.path().join(registration.home_name), owner_uid)?;
            if home.same_directory(&root)
                || accounts.iter().any(|account| {
                    account.alias == registration.alias
                        || account.scope == scope
                        || account.home.same_directory(&home)
                })
            {
                return Err(error(
                    ErrorKind::Contract,
                    "Conflicting account or home ownership",
                ));
            }
            accounts.push(RegisteredAccount {
                alias: registration.alias,
                scope,
                home,
            });
        }
        root.recheck()?;
        Ok(Self {
            root,
            accounts,
            authority,
        })
    }

    /// Obtain an authorized selection without parsing or rewriting native arguments.
    pub fn select<'a, 'invocation>(
        &'a self,
        mode: AccountMode,
        alias: &str,
        invocation: &'invocation NativeInvocation,
    ) -> AcsResult<AuthorizedInvocation<'a, 'invocation>> {
        if mode == AccountMode::CodexSwitchProxy {
            return Err(unsupported());
        }
        if !valid_name(alias) {
            return Err(error(
                ErrorKind::Authorization,
                "Choose a valid authorized account alias",
            ));
        }
        let account = self
            .accounts
            .iter()
            .find(|account| account.alias == alias)
            .ok_or_else(missing)?;
        Ok(AuthorizedInvocation {
            identity: self.verify(account)?,
            invocation,
        })
    }

    /// Recheck the exact scope from an existing trusted session binding or
    /// supervisor launch. Alias selection belongs to new sessions only.
    pub fn reauthorize(&self, scope: &ServerScope) -> AcsResult<ResolvedIdentity<'_>> {
        let account = self
            .accounts
            .iter()
            .find(|account| &account.scope == scope)
            .ok_or_else(missing)?;
        self.verify(account)
    }

    fn verify<'a>(&'a self, account: &'a RegisteredAccount) -> AcsResult<ResolvedIdentity<'a>> {
        self.root.recheck()?;
        account.home.recheck()?;
        let authorization = self.authority.verify(&account.scope, account.home.path());
        self.root.recheck()?;
        account.home.recheck()?;
        match authorization {
            NativeAuthorization::Verified { valid_until } if valid_until > SystemTime::now() => {
                Ok(ResolvedIdentity { account })
            }
            NativeAuthorization::Verified { .. } | NativeAuthorization::Expired => Err(error(
                ErrorKind::Authorization,
                "Account authorization expired. Ask the owner to renew access.",
            )),
            NativeAuthorization::Missing => Err(missing()),
            NativeAuthorization::UnsupportedIsolation => Err(unsupported()),
        }
    }
}

fn valid_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= 64
        && bytes
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

fn missing() -> Diagnostic {
    error(
        ErrorKind::Authorization,
        "Account authorization unavailable. Ask the owner for access.",
    )
}

fn unsupported() -> Diagnostic {
    Diagnostic {
        operation: "accounts.unsupported_isolation".into(),
        ..error(
            ErrorKind::Environment,
            "Verified native account isolation is required",
        )
    }
}

fn error(kind: ErrorKind, message: &'static str) -> Diagnostic {
    Diagnostic {
        kind,
        operation: "accounts.resolve".into(),
        location: None,
        message: message.into(),
        evidence: None,
    }
}

#[cfg(all(test, unix))]
mod tests;

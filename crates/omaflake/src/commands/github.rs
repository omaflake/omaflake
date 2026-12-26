// SPDX-License-Identifier: AGPL-3.0-or-later
//! `omaf github` (plan B212): the sign-in with omaflake's GitHub App – for runner VMs whose module asks for runners on
//! GitHub. omaflake makes each runner's one-hour registration token on this computer; the sign-in never enters a VM.

use omaflake_client::types::GithubStatusDto;
use serde_json::json;

use super::service;
use crate::util::Outcome;

fn print(s: &GithubStatusDto) {
    match &s.login {
        Some(login) => {
            println!("Signed in to GitHub as {login}");
            if s.orgs.is_empty() {
                println!("omaflake's GitHub App is installed in no organisation yet – install it: {}", s.install_url);
            }
            for o in &s.orgs {
                println!("  {}  (runner groups: {})", o.login, o.groups.join(", "));
            }
        }
        None if !s.available => println!("This omaflake has no GitHub App yet – sign-in is not available."),
        None => println!("Not signed in to GitHub – omaf github login"),
    }
}

pub fn status() -> Outcome {
    print(&service::rpc_as::<GithubStatusDto>("github.status", json!({}))?);
    Ok(())
}

/// Starts the device flow, shows the code and waits until it was typed at GitHub (Ctrl-C cancels)
pub fn login() -> Outcome {
    let mut shown = false;
    let job = service::rpc_job("github.login", json!({}), &mut |lines| {
        if !shown && !lines.is_empty() {
            // The job's first line: "Type the code … at …"
            if let Ok(s) = service::rpc_as::<GithubStatusDto>("github.status", json!({}))
                && let Some(p) = s.pending
            {
                println!("Open {} and type the code:\n\n    {}\n", p.verification_uri, p.user_code);
                println!("Waiting until it is typed (Ctrl-C cancels) …");
                shown = true;
            }
        }
    })?;
    service::finished(job, "Sign-in")?;
    status()
}

pub fn refresh() -> Outcome {
    print(&service::rpc_as::<GithubStatusDto>("github.refresh", json!({}))?);
    Ok(())
}

pub fn logout() -> Outcome {
    service::rpc("github.logout", json!({}))?;
    println!(
        "Signed out of GitHub. (omaflake's app stays authorised on GitHub until you revoke it there: Settings → Applications.)"
    );
    Ok(())
}

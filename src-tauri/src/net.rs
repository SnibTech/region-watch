//! Outgoing HTTPS, set up in one place: the system's own TLS, and the system's own list of
//! trusted certificate authorities. (Left to its default the list is a small built-in one
//! that the system's TLS could not match against some chains: requests to Google's push
//! service, and so to every Chrome and Android browser, failed before they were sent.)

use std::time::Duration;

/// No redirect is ever followed: the library would carry every header but Authorization and
/// Cookie along to wherever the answer points, also to another host and from https to http,
/// and turn a POST into a GET. An answer that points elsewhere comes back as it is.
pub fn agent(timeout: Duration, status_as_error: bool) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    ureq::Agent::config_builder().tls_config(tls).timeout_global(Some(timeout)).http_status_as_error(status_as_error).max_redirects(0).build().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs the internet, so it only runs when asked for: `cargo test -- --ignored the_push_services`.
    #[test]
    #[ignore]
    fn the_push_services_and_github_are_trusted() {
        let agent = agent(Duration::from_secs(15), false);
        for url in ["https://fcm.googleapis.com/", "https://updates.push.services.mozilla.com/", "https://web.push.apple.com/", "https://wns2-by3p.notify.windows.com/", "https://github.com/"] {
            let answer = agent.get(url).call();
            assert!(answer.is_ok(), "{url}: {:?}", answer.err());
        }
    }
}

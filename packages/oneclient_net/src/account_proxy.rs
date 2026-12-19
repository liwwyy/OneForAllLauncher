use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProxyProtocol {
    #[default]
    Http,
    Https,
    Socks5,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountProxy {
    protocol: ProxyProtocol,
    address: String,
}

impl std::fmt::Debug for AccountProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountProxy")
            .field("protocol", &self.protocol)
            .finish_non_exhaustive()
    }
}

impl AccountProxy {
    pub fn new(protocol: ProxyProtocol, address: &str) -> Result<Self, &'static str> {
        let this = Self {
            protocol,
            address: address.trim().to_owned(),
        };
        this.url()?;
        Ok(this)
    }

    pub fn protocol(&self) -> ProxyProtocol {
        self.protocol
    }
    pub fn address(&self) -> &str {
        &self.address
    }

    fn url(&self) -> Result<reqwest::Url, &'static str> {
        let scheme = match self.protocol {
            ProxyProtocol::Http => "http",
            ProxyProtocol::Https => "https",
            ProxyProtocol::Socks5 => "socks5h",
        };
        let url = reqwest::Url::parse(&format!("{scheme}://{}", self.address))
            .map_err(|_| "Invalid proxy address. Use user:pass@host:port or host:port.")?;
        if url.host_str().is_none()
            || self
                .address
                .rsplit_once(':')
                .is_none_or(|(_, port)| port.parse::<u16>().is_err() || port == "0")
            || !matches!(url.path(), "" | "/")
            || url.query().is_some()
            || url.fragment().is_some()
            || self.address.chars().any(char::is_whitespace)
        {
            return Err("Invalid proxy address. Use user:pass@host:port or host:port.");
        }
        Ok(url)
    }

    pub(crate) fn apply(
        &self,
        builder: reqwest::ClientBuilder,
    ) -> Result<reqwest::ClientBuilder, &'static str> {
        crate::install_crypto_provider();
        let url = self.url()?;
        let proxy = reqwest::Proxy::all(url).map_err(|_| "Invalid proxy configuration.")?;
        Ok(builder.no_proxy().proxy(proxy))
    }

    pub fn client(&self) -> Result<reqwest::Client, &'static str> {
        crate::install_crypto_provider();
        self.apply(
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .http1_only()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(30)),
        )?
        .build()
        .map_err(|_| "Could not configure the account proxy.")
    }

    pub async fn test(&self) -> Result<(), &'static str> {
        let response = self
            .client()?
            .get("https://api.minecraftservices.com/minecraft/profile")
            .send()
            .await
            .map_err(|_| "Could not connect through the proxy.")?;
        if matches!(response.status().as_u16(), 200 | 401 | 403) {
            Ok(())
        } else {
            Err("The proxy test returned an unexpected response.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn explicit_proxy_never_connects_directly_on_failure() {
        let target = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let blocked = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = blocked.local_addr().unwrap();
        drop(blocked);
        let proxy = AccountProxy::new(ProxyProtocol::Http, &address.to_string()).unwrap();
        let client = proxy
            .apply(reqwest::Client::builder().timeout(Duration::from_secs(1)))
            .unwrap()
            .build()
            .unwrap();
        let result = client
            .get(format!("http://{}/", target.local_addr().unwrap()))
            .send()
            .await;
        assert!(result.is_err());
        assert!(
            tokio::time::timeout(Duration::from_millis(100), target.accept())
                .await
                .is_err()
        );
    }

    #[test]
    fn parses_proxies_and_rejects_extra_urls() {
        let proxy = AccountProxy::new(ProxyProtocol::Socks5, "user:pass@localhost:1080").unwrap();
        assert_eq!(proxy.url().unwrap().scheme(), "socks5h");
        assert!(!format!("{proxy:?}").contains("pass"));
        for bad in [
            "localhost",
            "host:80/path",
            "http://host:1234",
            "host:12?query",
        ] {
            assert!(AccountProxy::new(ProxyProtocol::Http, bad).is_err());
        }
    }
}

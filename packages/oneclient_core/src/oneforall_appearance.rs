//! Player textures on the selected OneForAll account's Drasl realm.
use std::io::Cursor;
use std::time::Duration;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use bytes::Bytes;
use image::{ImageFormat, ImageReader};
use oneclient_auth::MinecraftAccount;
use reqwest::{Client, Method, Response, StatusCode, Url, redirect::Policy};
use serde::Deserialize;
use uuid::Uuid;

use crate::LauncherState;

const SERVICES: &str = "services/minecraft/profile";
const SKIN_LIMIT: usize = 2 * 1024 * 1024;
const MAX_TEXTURE_EDGE: u32 = 1024;
const RESPONSE_LIMIT: usize = 64 * 1024;

#[derive(Clone, PartialEq, Deserialize)]
pub struct CapePreset {
    pub id: String,
    pub name: String,
}

#[derive(Clone, PartialEq, Deserialize)]
pub struct CapePresets {
    pub presets: Vec<CapePreset>,
    pub active: Option<String>,
}

#[derive(Clone, PartialEq)]
pub struct Appearance {
    pub skin: Option<(Bytes, bool)>,
    pub has_skin: bool,
    pub slim: bool,
    pub cape: Option<Bytes>,
    pub has_cape: bool,
    pub capes: Option<CapePresets>,
}

pub enum Change {
    UploadSkin { png: Bytes, slim: bool },
    ResetSkin,
    SelectCape(Option<String>),
}

#[derive(Deserialize)]
struct SessionProfile {
    id: Uuid,
    properties: Vec<Property>,
}

#[derive(Deserialize)]
struct Property {
    name: String,
    value: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
struct Textures {
    skin: Option<Texture>,
    cape: Option<Texture>,
}

#[derive(Deserialize)]
struct Texture {
    url: Url,
    metadata: Option<TextureMetadata>,
}

impl Texture {
    fn slim(&self) -> bool {
        self.metadata
            .as_ref()
            .and_then(|meta| meta.model.as_deref())
            == Some("slim")
    }
}

#[derive(Deserialize)]
struct TextureMetadata {
    model: Option<String>,
}

#[derive(Deserialize)]
struct RenamedProfile {
    id: Uuid,
    name: String,
}

pub async fn rename_account(state: &LauncherState, id: Uuid, name: String) -> Result<(), String> {
    oneclient_auth::validate_offline_username(&name).map_err(|error| error.to_string())?;
    let account = state.auth.get_account(id).await.ok_or("This account is no longer available.")?;
    if !account.is_oneforall() && !account.is_offline() {
        return Err("This account cannot be renamed here.".into());
    }
    if state.auth.list_accounts().await.iter().any(|entry| entry.id != id
        && entry.kind == account.kind && entry.authlib_url() == account.authlib_url()
        && entry.username.eq_ignore_ascii_case(&name))
    {
        return Err("An account with that name is already in the launcher.".into());
    }
    if account.is_oneforall() {
        let client = Drasl::connect(state, id).await?;
        let response = client.services(Method::PUT, &format!("launcher-name/{name}"))?
            .send().await.map_err(|_| "Could not reach the OneForAll account server.")?;
        let renamed: RenamedProfile = match response.status() {
            StatusCode::OK => json(response).await?,
            StatusCode::NOT_FOUND => return Err("This OneForAll server does not support launcher renames yet.".into()),
            StatusCode::CONFLICT => return Err("That username is taken.".into()),
            StatusCode::BAD_REQUEST => return Err("The OneForAll server rejected that username.".into()),
            StatusCode::FORBIDDEN => return Err("Username changes are disabled on this OneForAll server.".into()),
            _ => return Err("Could not rename the OneForAll account. Sign in again if your session expired.".into()),
        };
        if renamed.id != account.game_id() || renamed.name != name {
            return Err("The account server returned an unexpected player profile.".into());
        }
    }
    state.auth.rename_account(id, name).await.map_err(|error| error.to_string())
}

struct Drasl {
    root: Url,
    http: Client,
    account: MinecraftAccount,
}

impl Drasl {
    async fn account(state: &LauncherState, id: Uuid) -> Result<MinecraftAccount, String> {
        state
            .auth
            .get_account(id)
            .await
            .filter(MinecraftAccount::is_oneforall)
            .ok_or_else(|| "The selected OneForAll account is no longer available.".into())
    }

    async fn connect(state: &LauncherState, id: Uuid) -> Result<Self, String> {
        let account = Self::account(state, id).await?;
        let root = services_root(account.authlib_url().ok_or("Missing OneForAll realm.")?)?;
        let account = if account.is_expired() {
            state
                .auth
                .refresh_account(id)
                .await
                .map_err(|_| "Sign in to OneForAll again to update your appearance.")?
        } else {
            account
        };
        // A realm switch while refreshing must never forward the new account's token.
        if !account.is_oneforall()
            || account.access_token.is_empty()
            || account
                .authlib_url()
                .and_then(|root| services_root(root).ok())
                != Some(root.clone())
        {
            return Err("Sign in to OneForAll again to update your appearance.".into());
        }

        Self::new(root, account)
    }

    fn new(root: Url, account: MinecraftAccount) -> Result<Self, String> {
        let http = Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(15))
            .build()
            .map_err(|_| "Could not initialize the OneForAll appearance client.")?;
        Ok(Self {
            root,
            http,
            account,
        })
    }

    fn endpoint(&self, path: &str) -> Result<Url, String> {
        self.root
            .join(path)
            .map_err(|_| "Invalid OneForAll realm URL.".into())
    }

    fn services(&self, method: Method, suffix: &str) -> Result<reqwest::RequestBuilder, String> {
        let url = self.endpoint(&format!("{SERVICES}/{suffix}"))?;
        Ok(self
            .http
            .request(method, url)
            .bearer_auth(&self.account.access_token))
    }

    async fn texture_urls(&self) -> Result<Textures, String> {
        let player = self.account.game_id();
        let url = self.endpoint(&format!("session/minecraft/profile/{}", player.simple()))?;
        let profile: SessionProfile = json(send(self.http.get(url)).await?).await?;
        if profile.id != player {
            return Err("OneForAll returned a different player profile.".into());
        }
        let Some(property) = profile
            .properties
            .into_iter()
            .find(|item| item.name == "textures")
        else {
            return Ok(Textures::default());
        };
        let decoded = STANDARD
            .decode(property.value)
            .map_err(|_| "Invalid OneForAll texture data.")?;
        #[derive(Deserialize)]
        struct ProfileTextures {
            textures: Textures,
        }
        let profile: ProfileTextures =
            serde_json::from_slice(&decoded).map_err(|_| "Invalid OneForAll texture data.")?;
        Ok(profile.textures)
    }

    async fn capes(&self) -> Result<Option<CapePresets>, String> {
        let response = send(self.services(Method::GET, "capes/presets")?).await?;
        if response.status() == StatusCode::NOT_FOUND {
            Ok(None)
        } else {
            json(response).await.map(Some)
        }
    }

    async fn preview(&self, texture: Texture, cape: bool) -> Option<Bytes> {
        // Restrict requests to the selected Drasl origin and never add a bearer to texture URLs.
        if texture.url.origin() != self.root.origin()
            || !texture.url.username().is_empty()
            || texture.url.password().is_some()
            || texture.url.query().is_some()
            || texture.url.fragment().is_some()
        {
            return None;
        }
        let response = send(self.http.get(texture.url)).await.ok()?;
        let png = limited_body(checked(response).ok()?, SKIN_LIMIT)
            .await
            .ok()?;
        validate_png(&png, cape).ok()?;
        Some(png.into())
    }
}

pub async fn load(state: &LauncherState, id: Uuid) -> Result<Appearance, String> {
    let drasl = Drasl::connect(state, id).await?;
    let (textures, capes) = tokio::try_join!(drasl.texture_urls(), drasl.capes())?;
    let has_skin = textures.skin.is_some();
    let has_cape = textures.cape.is_some();
    let slim = textures.skin.as_ref().is_some_and(Texture::slim);
    let skin = async {
        let skin = textures.skin?;
        drasl.preview(skin, false).await.map(|png| (png, slim))
    };
    let cape = async { drasl.preview(textures.cape?, true).await };
    let (skin, cape) = tokio::join!(skin, cape);
    Ok(Appearance {
        skin,
        has_skin,
        slim,
        cape,
        has_cape,
        capes,
    })
}

pub async fn preview_skin(
    state: &LauncherState,
    id: Uuid,
) -> Result<Option<(Bytes, bool)>, String> {
    let account = Drasl::account(state, id).await?;
    let root = services_root(account.authlib_url().ok_or("Missing OneForAll realm.")?)?;
    let drasl = Drasl::new(root, account)?;
    let Some(texture) = drasl.texture_urls().await?.skin else {
        return Ok(None);
    };
    let slim = texture.slim();
    // The public session profile and texture requests cannot send a bearer.
    Ok(drasl.preview(texture, false).await.map(|png| (png, slim)))
}

pub async fn preview_cape(
    state: &LauncherState,
    account: Uuid,
    preset: &str,
) -> Result<Bytes, String> {
    if preset.is_empty()
        || preset.len() > 64
        || !preset.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
    {
        return Err("Invalid OneForAll cape preset.".into());
    }
    let drasl = Drasl::connect(state, account).await?;
    let request = drasl.services(Method::GET, &format!("capes/presets/{preset}/texture"))?;
    let png = limited_body(checked(send(request).await?)?, SKIN_LIMIT).await?;
    validate_png(&png, true)?;
    Ok(png.into())
}

pub async fn apply(state: &LauncherState, id: Uuid, change: Change) -> Result<(), String> {
    let drasl = Drasl::connect(state, id).await?;
    drasl.apply(change).await
}

pub async fn apply_outfit(
    state: &LauncherState,
    id: Uuid,
    skin: Option<(Bytes, bool)>,
    cape: Option<String>,
) -> Result<(), String> {
    let drasl = Drasl::connect(state, id).await?;
    if let Some(id) = cape.as_ref()
        && !drasl
            .capes()
            .await?
            .is_some_and(|catalog| catalog.presets.iter().any(|preset| &preset.id == id))
    {
        return Err("This outfit's cape is no longer approved by your OneForAll server.".into());
    }
    let skin_changed = skin.is_some();
    if let Some((png, slim)) = skin {
        drasl
            .apply(Change::UploadSkin { png, slim })
            .await
            .map_err(|error| format!("Could not apply the outfit skin. {error}"))?;
    }

    drasl
        .apply(Change::SelectCape(cape))
        .await
        .map_err(|error| {
            if skin_changed {
                format!("The outfit skin changed, but the cape could not be applied. {error}")
            } else {
                error
            }
        })
}

impl Drasl {
    async fn apply(&self, change: Change) -> Result<(), String> {
        let request = match change {
            Change::UploadSkin { png, slim } => {
                validate_png(&png, false)?;
                let skin = reqwest::multipart::Part::bytes(png.to_vec())
                    .file_name("skin.png")
                    .mime_str("image/png")
                    .map_err(|_| "Could not prepare the skin upload.")?;
                let form = reqwest::multipart::Form::new()
                    .text("variant", if slim { "slim" } else { "classic" })
                    .part("file", skin);
                self.services(Method::POST, "skins")?.multipart(form)
            }
            Change::ResetSkin => self.services(Method::DELETE, "skins/active")?,
            Change::SelectCape(None) => self.services(Method::DELETE, "capes/active")?,
            Change::SelectCape(Some(id)) => self
                .services(Method::PUT, "capes/active")?
                .json(&serde_json::json!({ "capeId": id })),
        };
        checked(send(request).await?)?;
        Ok(())
    }
}

fn services_root(raw: &str) -> Result<Url, String> {
    let mut root = Url::parse(raw).map_err(|_| "Invalid OneForAll realm URL.")?;
    let loopback = matches!(root.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(root.scheme() == "https" || root.scheme() == "http" && loopback)
        || root.host_str().is_none()
        || !root.username().is_empty()
        || root.password().is_some()
        || root.query().is_some()
        || root.fragment().is_some()
    {
        return Err("Invalid OneForAll realm URL.".into());
    }
    let path = root
        .path()
        .trim_end_matches('/')
        .strip_suffix("/authlib-injector")
        .ok_or("Invalid OneForAll authentication path.")?;
    root.set_path(&format!("{path}/"));
    Ok(root)
}

async fn send(request: reqwest::RequestBuilder) -> Result<Response, String> {
    request
        .send()
        .await
        .map_err(|_| "Could not reach OneForAll.".into())
}

fn checked(response: Response) -> Result<Response, String> {
    match response.status() {
        status if status.is_success() => Ok(response),
        StatusCode::UNAUTHORIZED => {
            Err("Sign in to OneForAll again to update your appearance.".into())
        }
        StatusCode::TOO_MANY_REQUESTS => {
            Err("OneForAll is rate limiting these requests. Try again shortly.".into())
        }
        status => Err(format!(
            "OneForAll rejected the appearance request (HTTP {}).",
            status.as_u16()
        )),
    }
}

async fn json<T: serde::de::DeserializeOwned>(response: Response) -> Result<T, String> {
    let payload = limited_body(checked(response)?, RESPONSE_LIMIT).await?;
    serde_json::from_slice(&payload).map_err(|_| "Invalid OneForAll appearance response.".into())
}

async fn limited_body(mut response: Response, limit: usize) -> Result<Vec<u8>, String> {
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "OneForAll response was interrupted.")?
    {
        if chunk.len() > limit - body.len() {
            return Err("The OneForAll appearance response was too large.".into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn validate_png(png: &[u8], cape: bool) -> Result<(), String> {
    if png.len() > SKIN_LIMIT {
        return Err("The PNG exceeds the 2 MiB launcher preview limit.".into());
    }
    let (width, height) = ImageReader::with_format(Cursor::new(png), ImageFormat::Png)
        .into_dimensions()
        .map_err(|_| "Choose a valid PNG texture.")?;
    let valid_height = height == width / 2 || (!cape && height == width);
    if !(64..=MAX_TEXTURE_EDGE).contains(&width) || width % 64 != 0 || !valid_height {
        return Err(if cape {
            "Choose a 64×32 cape PNG or a proportional multiple."
        } else {
            "Choose a 64×64 or 64×32 skin PNG, or a proportional multiple."
        }
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_routes_preserve_the_realm_and_require_safe_origins() {
        let root =
            services_root("https://account.example.test/oneforall/authlib-injector/").unwrap();
        assert_eq!(
            root.join("services/minecraft/profile/skins")
                .unwrap()
                .as_str(),
            "https://account.example.test/oneforall/services/minecraft/profile/skins",
        );
        assert!(services_root("http://127.0.0.1:25585/authlib-injector").is_ok());
        assert!(services_root("http://account.example.test/authlib-injector").is_err());
        assert!(services_root("https://account.example.test/authlib-injector?other=1").is_err());
    }

    #[test]
    fn preview_validation_accepts_skin_and_cape_geometry() {
        let png = |width, height| {
            let mut out = Cursor::new(Vec::new());
            image::DynamicImage::new_rgba8(width, height)
                .write_to(&mut out, ImageFormat::Png)
                .unwrap();
            out.into_inner()
        };
        assert!(validate_png(&png(64, 64), false).is_ok());
        assert!(validate_png(&png(128, 64), true).is_ok());
        assert!(validate_png(&png(64, 64), true).is_err());
        assert!(validate_png(&png(96, 96), false).is_err());
        assert!(validate_png(b"not a PNG", false).is_err());
    }
}

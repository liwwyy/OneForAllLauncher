//! Local data and actions for the existing Wardrobe views.
use oneclient_auth::MinecraftAccount;
use oneclient_core::local_skin::{
    catalog,
    library::{self, Action, Kind, Snapshot},
};
use oneclient_core::oneforall_appearance::{self, Appearance, Change};
use oneclient_mc::{MojangCape, MojangFullPlayerProfile, MojangSkin, SkinVariant};
use oneclient_polyplus::api::{OutfitInfo, OutfitList, SkinInfo, SkinList, SkinModel};
use uuid::Uuid;

use super::{CapeImportSource, WardrobeAction, mojang_read_message};
use crate::i18n::{t, tf};

pub fn look(account: Uuid, snapshot: &Snapshot) -> MojangFullPlayerProfile {
    let lib = &snapshot.library;
    let state = |id, selected| {
        if Some(id) == selected {
            "ACTIVE"
        } else {
            "INACTIVE"
        }
        .into()
    };
    let skins = lib
        .textures
        .iter()
        .filter(|skin| Some(skin.id) == lib.skin)
        .map(|skin| MojangSkin {
            id: skin.id.to_string(),
            url: skin.id.to_string(),
            state: state(skin.id, lib.skin),
            variant: if skin.slim {
                SkinVariant::Slim
            } else {
                SkinVariant::Classic
            },
        })
        .collect();
    let mut capes: Vec<_> = catalog::capes()
        .map(|cape| MojangCape {
            id: cape.id().to_string(),
            alias: cape.name.into(),
            url: cape.url(),
            state: state(cape.id(), lib.cape),
        })
        .collect();
    for cape in lib.textures.iter().filter(|item| item.kind == Kind::Cape) {
        let id = cape.id.to_string();
        if !capes.iter().any(|existing| existing.id == id) {
            capes.push(MojangCape {
                id,
                alias: cape.name.clone(),
                url: String::new(),
                state: state(cape.id, lib.cape),
            });
        }
    }
    MojangFullPlayerProfile {
        id: account.to_string(),
        username: String::new(),
        skins,
        capes,
    }
}

pub fn skins(snapshot: &Snapshot) -> SkinList {
    SkinList {
        limit: library::LIMIT,
        skins: snapshot
            .library
            .textures
            .iter()
            .filter(|item| item.kind == Kind::Skin)
            .map(|item| SkinInfo {
                id: item.number,
                name: item.name.clone(),
                url: item.id.to_string(),
                hash: item.id.to_string(),
                model: if item.slim {
                    SkinModel::Slim
                } else {
                    SkinModel::Classic
                },
                favorite: item.favorite,
                created_at: String::new(),
            })
            .collect(),
    }
}

const CURRENT_DRASL_SKIN: &str = "oneforall-current-skin";

pub fn drasl_skin_id(appearance: &Appearance, snapshot: Option<&Snapshot>) -> Option<Uuid> {
    let (png, slim) = appearance.skin.as_ref()?;
    let snapshot = snapshot?;
    let matching = snapshot
        .library
        .textures
        .iter()
        .find(|texture| {
            texture.kind == Kind::Skin
                && texture.slim == *slim
                && snapshot.image(Some(texture.id)).as_ref() == Some(png)
        })
        .or_else(|| {
            snapshot.library.textures.iter().find(|texture| {
                texture.kind == Kind::Skin && snapshot.image(Some(texture.id)).as_ref() == Some(png)
            })
        });
    matching.map(|texture| texture.id)
}

pub fn drasl_look(
    account: Uuid,
    appearance: &Appearance,
    snapshot: Option<&Snapshot>,
) -> MojangFullPlayerProfile {
    let skins = if appearance.has_skin {
        let id = drasl_skin_id(appearance, snapshot)
            .map(|id| id.to_string())
            .unwrap_or_else(|| CURRENT_DRASL_SKIN.into());
        vec![MojangSkin {
            id: id.clone(),
            url: id,
            state: "ACTIVE".into(),
            variant: if appearance.slim {
                SkinVariant::Slim
            } else {
                SkinVariant::Classic
            },
        }]
    } else {
        Vec::new()
    };
    let capes = appearance
        .capes
        .iter()
        .flat_map(|catalog| {
            catalog.presets.iter().map(|preset| MojangCape {
                id: preset.id.clone(),
                alias: preset.name.clone(),
                state: if catalog.active.as_ref() == Some(&preset.id) {
                    "ACTIVE"
                } else {
                    "INACTIVE"
                }
                .into(),
                url: String::new(),
            })
        })
        .collect();
    MojangFullPlayerProfile {
        id: account.to_string(),
        username: String::new(),
        skins,
        capes,
    }
}

pub fn drasl_outfits(snapshot: &Snapshot, appearance: Option<&Appearance>) -> OutfitList {
    let mut outfits = outfits(snapshot);
    outfits.active_outfit_id = appearance.and_then(|look| {
        let skin = drasl_skin_id(look, Some(snapshot));
        let cape = look
            .capes
            .as_ref()
            .and_then(|presets| presets.active.as_deref());
        if (look.has_skin && skin.is_none()) || (look.has_cape && cape.is_none()) {
            return None;
        }
        snapshot
            .library
            .outfits
            .iter()
            .find(|outfit| {
                outfit.skin == skin
                    && outfit.cape_preset.as_deref() == cape
                    && (skin.is_none() || outfit.slim == look.slim)
            })
            .map(|outfit| outfit.number)
    });
    outfits
}

pub fn outfits(snapshot: &Snapshot) -> OutfitList {
    let lib = &snapshot.library;
    OutfitList {
        limit: library::LIMIT,
        active_outfit_id: lib
            .outfits
            .iter()
            .find(|o| Some(o.id) == lib.outfit)
            .map(|o| o.number),
        outfits: lib
            .outfits
            .iter()
            .map(|o| OutfitInfo {
                id: o.number,
                name: o.name.clone(),
                favorite: o.favorite,
                skin_id: lib
                    .textures
                    .iter()
                    .find(|s| Some(s.id) == o.skin)
                    .map(|s| s.number),
                mojang_cape_id: o
                    .cape_preset
                    .clone()
                    .or_else(|| o.cape.map(|id| id.to_string())),
                particle_color: None,
                blank: false,
                equipped: Default::default(),
                created_at: String::new(),
                updated_at: String::new(),
            })
            .collect(),
    }
}

async fn item_id(account: Uuid, number: i32, outfit: bool) -> Result<Uuid, String> {
    let lib = library::metadata(account)
        .await
        .map_err(|err| err.to_string())?;
    let id = if outfit {
        lib.outfits
            .iter()
            .find(|item| item.number == number)
            .map(|item| item.id)
    } else {
        lib.textures
            .iter()
            .find(|item| item.number == number && item.kind == Kind::Skin)
            .map(|item| item.id)
    };
    id.ok_or_else(|| t("fork.wardrobe.missing_item").into())
}

fn id(value: &str) -> Result<Uuid, String> {
    Uuid::parse_str(value).map_err(|_| t("fork.wardrobe.missing_item").into())
}

fn file_name(path: &std::path::Path) -> Option<String> {
    path.file_stem()
        .map(|stem| {
            stem.to_string_lossy()
                .chars()
                .filter(|c| !c.is_control())
                .take(64)
                .collect::<String>()
        })
        .filter(|name| !name.trim().is_empty())
}

pub(super) async fn run(
    account: MinecraftAccount,
    action: WardrobeAction,
) -> Result<String, String> {
    let state = crate::launcher::state().map_err(|err| err.to_string())?;
    let requester = &state.services.requester;
    let account_id = account.id;
    if account.is_oneforall() {
        match &action {
            WardrobeAction::MojangCape { cape, name, .. } => {
                oneforall_appearance::apply(&state, account_id, Change::SelectCape(cape.clone()))
                    .await?;
                let message = if cape.is_some() {
                    "oneclient.wardrobe.cape.equipped"
                } else {
                    "oneclient.wardrobe.cape.removed"
                };
                return Ok(tf(message, &[name]));
            }
            WardrobeAction::ResetLocalSkin { .. } => {
                oneforall_appearance::apply(&state, account_id, Change::ResetSkin).await?;
                return Ok(t("fork.wardrobe.default_skin_active").into());
            }
            WardrobeAction::WearSkin {
                url, slim, name, ..
            } => {
                let snapshot = library::snapshot(account_id)
                    .await
                    .map_err(|err| err.to_string())?;
                let png = snapshot
                    .image(Some(id(url)?))
                    .ok_or_else(|| t("fork.wardrobe.missing_item").to_string())?;
                oneforall_appearance::apply(
                    &state,
                    account_id,
                    Change::UploadSkin { png, slim: *slim },
                )
                .await?;
                return Ok(tf("oneclient.wardrobe.wear.wearing_done", &[name]));
            }
            WardrobeAction::ApplyOutfit { id, name, .. } => {
                let snapshot = library::snapshot(account_id)
                    .await
                    .map_err(|err| err.to_string())?;
                let outfit = snapshot
                    .library
                    .outfits
                    .iter()
                    .find(|item| item.number == *id)
                    .ok_or_else(|| t("fork.wardrobe.missing_item").to_string())?;
                let skin = outfit
                    .skin
                    .map(|id| {
                        snapshot
                            .image(Some(id))
                            .map(|png| (png, outfit.slim))
                            .ok_or_else(|| t("fork.wardrobe.missing_item").to_string())
                    })
                    .transpose()?;
                oneforall_appearance::apply_outfit(
                    &state,
                    account_id,
                    skin,
                    outfit.cape_preset.clone(),
                )
                .await?;
                return Ok(tf("oneclient.wardrobe.wear.wearing_done", &[name]));
            }
            WardrobeAction::AddLocalCape { .. } | WardrobeAction::DeleteLocalCape { .. } => {
                return Err(
                    "Only server-approved capes are available for OneForAll accounts.".into(),
                );
            }
            _ => {}
        }
    }
    let outfit = matches!(
        &action,
        WardrobeAction::FavoriteOutfit { .. } | WardrobeAction::DeleteOutfit { .. }
    );
    let (change, status) = match action {
        WardrobeAction::MojangCape { cape, name, .. } => {
            let selected = cape.as_deref().map(id).transpose()?;
            if let Some(cape) = catalog::capes().find(|cape| Some(cape.id()) == selected) {
                library::select_catalog_cape(&account, cape, requester)
                    .await
                    .map_err(|err| err.to_string())?;
                return Ok(tf("oneclient.wardrobe.cape.equipped", &[&name]));
            }
            let message = if selected.is_some() {
                "oneclient.wardrobe.cape.equipped"
            } else {
                "oneclient.wardrobe.cape.removed"
            };
            (
                Action::Select {
                    kind: Kind::Cape,
                    id: selected,
                },
                tf(message, &[&name]),
            )
        }
        WardrobeAction::WearSkin { url, name, .. } => (
            Action::Select {
                kind: Kind::Skin,
                id: Some(id(&url)?),
            },
            tf("oneclient.wardrobe.wear.wearing_done", &[&name]),
        ),
        WardrobeAction::ResetLocalSkin { .. } => (
            Action::Select {
                kind: Kind::Skin,
                id: None,
            },
            t("fork.wardrobe.default_skin_active").into(),
        ),
        WardrobeAction::AddLocalCape { source, name, .. } => {
            let (bytes, name) = match source {
                CapeImportSource::File(path) => (
                    library::read_file(&path)
                        .await
                        .map_err(|err| tf("fork.wardrobe.cape_file_read_failed", &[&err]))?,
                    name.or_else(|| file_name(&path)),
                ),
                CapeImportSource::Url(url) => (
                    library::download(requester, &url)
                        .await
                        .map_err(|err| err.to_string())?,
                    name,
                ),
            };
            let name = name.unwrap_or_else(|| t("fork.wardrobe.imported_cape").into());
            let status = tf("oneclient.wardrobe.cape.equipped", &[&name]);
            (
                Action::Import {
                    kind: Kind::Cape,
                    name,
                    bytes,
                    slim: false,
                    wear: true,
                },
                status,
            )
        }
        WardrobeAction::DeleteLocalCape {
            id: cape_id, name, ..
        } => {
            let id = id(&cape_id)?;
            let lib = library::metadata(account_id)
                .await
                .map_err(|err| err.to_string())?;
            if catalog::capes().any(|cape| cape.id() == id)
                || !lib
                    .textures
                    .iter()
                    .any(|item| item.id == id && item.kind == Kind::Cape)
            {
                return Err(t("fork.wardrobe.missing_item").into());
            }
            (
                Action::Delete { id },
                tf("oneclient.wardrobe.deleted", &[&name]),
            )
        }
        WardrobeAction::AddSkinFile {
            path, slim, name, ..
        } => {
            let bytes = library::read_file(&path)
                .await
                .map_err(|err| tf("oneclient.wardrobe.skin.file_read_failed", &[&err]))?;
            let name = name
                .or_else(|| file_name(&path))
                .unwrap_or_else(|| t("fork.wardrobe.imported_skin").into());
            let status = tf("oneclient.wardrobe.wear.wearing_done", &[&name]);
            (
                Action::Import {
                    kind: Kind::Skin,
                    name,
                    bytes,
                    slim,
                    wear: true,
                },
                status,
            )
        }
        WardrobeAction::AddSkinUrl {
            url, slim, name, ..
        } => {
            let bytes = library::download(requester, &url)
                .await
                .map_err(|err| err.to_string())?;
            let name = name.unwrap_or_else(|| t("fork.wardrobe.imported_skin").into());
            let status = tf("oneclient.wardrobe.wear.wearing_done", &[&name]);
            (
                Action::Import {
                    kind: Kind::Skin,
                    name,
                    bytes,
                    slim,
                    wear: true,
                },
                status,
            )
        }
        WardrobeAction::AddSkinUsername { username, .. } => {
            let (uuid, name) = oneclient_mc::resolve_username(requester, &username)
                .await
                .map_err(|err| {
                    if matches!(err, oneclient_mc::McError::Minecraft(_))
                        || matches!(err.http_status(), Some(204 | 404))
                    {
                        tf("oneclient.wardrobe.skin.player_not_found", &[&username])
                    } else {
                        mojang_read_message(err)
                    }
                })?;
            let profile = oneclient_mc::fetch_player_profile(requester, &uuid)
                .await
                .map_err(mojang_read_message)?;
            let Some(url) = profile.skin_url.as_deref() else {
                return Err(tf("oneclient.wardrobe.skin.default_skin", &[&name]));
            };
            let bytes = library::download(requester, url)
                .await
                .map_err(|err| err.to_string())?;
            let status = tf("oneclient.wardrobe.skin.saved_player", &[&name]);
            (
                Action::Import {
                    kind: Kind::Skin,
                    name,
                    bytes,
                    slim: profile.is_slim,
                    wear: false,
                },
                status,
            )
        }
        WardrobeAction::RenameSkin { id, old, name, .. } => (
            Action::Rename {
                id: item_id(account_id, id, false).await?,
                name: name.clone(),
            },
            tf("oneclient.wardrobe.renamed", &[&old, &name.trim()]),
        ),
        WardrobeAction::RenameOutfit { id, old, name, .. } => (
            Action::Rename {
                id: item_id(account_id, id, true).await?,
                name: name.clone(),
            },
            tf("oneclient.wardrobe.renamed", &[&old, &name.trim()]),
        ),
        WardrobeAction::FavoriteSkin {
            id, favorite, name, ..
        }
        | WardrobeAction::FavoriteOutfit {
            id, favorite, name, ..
        } => {
            let message = if favorite {
                "oneclient.wardrobe.favorite.added"
            } else {
                "oneclient.wardrobe.favorite.removed"
            };
            (
                Action::Favorite {
                    id: item_id(account_id, id, outfit).await?,
                    value: favorite,
                },
                tf(message, &[&name]),
            )
        }
        WardrobeAction::SkinArms { id, slim, name, .. } => {
            let message = if slim {
                "oneclient.wardrobe.skin.arms.slim"
            } else {
                "oneclient.wardrobe.skin.arms.classic"
            };
            (
                Action::Model {
                    id: item_id(account_id, id, false).await?,
                    slim,
                },
                tf(message, &[&name]),
            )
        }
        WardrobeAction::DeleteSkin { id, name, .. }
        | WardrobeAction::DeleteOutfit { id, name, .. } => (
            Action::Delete {
                id: item_id(account_id, id, outfit).await?,
            },
            tf("oneclient.wardrobe.deleted", &[&name]),
        ),
        WardrobeAction::ApplyOutfit { id, name, .. } => (
            Action::ApplyOutfit {
                id: item_id(account_id, id, true).await?,
            },
            tf("oneclient.wardrobe.wear.wearing_done", &[&name]),
        ),
        WardrobeAction::CreateOutfit { .. } => {
            let lib = library::metadata(account_id)
                .await
                .map_err(|err| err.to_string())?;
            let name = (1..=library::LIMIT + 1)
                .map(|number| tf("fork.wardrobe.outfit_name", &[&number]))
                .find(|name| lib.outfits.iter().all(|item| item.name != *name))
                .unwrap_or_else(|| t("oneclient.wardrobe.preview.outfit").into());
            let status = tf("oneclient.wardrobe.outfit.saved", &[&name]);
            let capture = if account.is_oneforall() {
                let appearance = oneforall_appearance::load(&state, account_id).await?;
                let cape_preset = appearance.capes.and_then(|presets| presets.active);
                if (appearance.has_skin && appearance.skin.is_none())
                    || (appearance.has_cape && cape_preset.is_none())
                {
                    return Err("Could not save the current Drasl appearance. Choose a saved skin and an approved cape, or reset them first.".into());
                }
                Action::CaptureOutfit {
                    name,
                    skin: appearance.skin.map(|(bytes, slim)| (bytes.to_vec(), slim)),
                    cape_preset,
                }
            } else {
                Action::SaveOutfit { name }
            };
            (capture, status)
        }
        _ => return Err(t("fork.wardrobe.cosmetics_disabled").into()),
    };
    let change = if account.is_oneforall() {
        match change {
            Action::Import {
                name,
                kind: Kind::Skin,
                bytes,
                slim,
                wear: true,
            } => {
                let (bytes, slim) =
                    library::prepare_skin(bytes, slim).map_err(|err| err.to_string())?;
                library::apply(
                    &account,
                    Action::Import {
                        name,
                        kind: Kind::Skin,
                        bytes: bytes.clone(),
                        slim,
                        wear: false,
                    },
                )
                .await
                .map_err(|err| err.to_string())?;
                return oneforall_appearance::apply(
                    &state,
                    account_id,
                    Change::UploadSkin {
                        png: bytes.into(),
                        slim,
                    },
                )
                .await
                .map(|()| status)
                .map_err(|err| {
                    format!("The skin was saved locally, but could not be equipped. {err}")
                });
            }
            Action::Model { id, slim } => {
                let snapshot = library::snapshot(account_id)
                    .await
                    .map_err(|err| err.to_string())?;
                let appearance = oneforall_appearance::load(&state, account_id).await?;
                if drasl_skin_id(&appearance, Some(&snapshot)) == Some(id)
                    && let Some((png, _)) = appearance.skin
                {
                    oneforall_appearance::apply(
                        &state,
                        account_id,
                        Change::UploadSkin { png, slim },
                    )
                    .await?;
                }
                Action::Model { id, slim }
            }
            change => change,
        }
    } else {
        change
    };
    library::apply(&account, change)
        .await
        .map_err(|err| err.to_string())?;
    Ok(status)
}

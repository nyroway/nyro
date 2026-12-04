//! Edit personal gateway resources without exposing stored credentials.
use crate::Error;
use nyro_config::gateway::{StoredConfig, client_key_digest};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Providers,
    Models,
    Mcps,
    Keys,
}

impl Kind {
    pub fn parse(name: &str) -> Result<Self, Error> {
        match name {
            "providers" => Ok(Self::Providers),
            "models" => Ok(Self::Models),
            "mcps" => Ok(Self::Mcps),
            "keys" => Ok(Self::Keys),
            _ => Err(Error::NotFound),
        }
    }
}

fn public_row<T: Serialize>(row: &T) -> Value {
    let mut value = serde_json::to_value(row).expect("gateway resource is serializable");
    let fields = value
        .as_object_mut()
        .expect("gateway resource is an object");
    let has_key = fields.remove("api_key").is_some_and(|key| key.is_string());
    fields.insert("has_api_key".into(), Value::Bool(has_key));
    if let Some(url) = fields.get_mut("api_base")
        && let Some((base, _)) = url.as_str().and_then(|s| s.split_once('?'))
    {
        *url = Value::String(base.to_owned());
        fields.insert("has_url_query".into(), Value::Bool(true));
    }
    value
}

pub fn list(state: &StoredConfig, kind: Kind) -> Vec<Value> {
    match kind {
        Kind::Providers => state.providers.iter().map(public_row).collect(),
        Kind::Models => state.models.iter().map(public_row).collect(),
        Kind::Mcps => state.mcps.iter().map(public_row).collect(),
        Kind::Keys => state.keys.keys().map(|id| json!({ "id": id })).collect(),
    }
}

pub fn get(state: &StoredConfig, kind: Kind, id: &str) -> Result<Value, Error> {
    match kind {
        Kind::Providers => state.providers.iter().find(|p| p.id == id).map(public_row),
        Kind::Models => state.models.iter().find(|m| m.id == id).map(public_row),
        Kind::Mcps => state.mcps.iter().find(|m| m.id == id).map(public_row),
        Kind::Keys => state.keys.get(id).map(|_| json!({ "id": id })),
    }
    .ok_or(Error::NotFound)
}

/// Apply to a candidate owned by the caller. A PUT can rename an entry.
pub fn edit(
    state: &mut StoredConfig,
    kind: Kind,
    previous_id: Option<&str>,
    value: Option<Value>,
    generate_key: impl FnOnce() -> String,
) -> Result<Option<Value>, Error> {
    match kind {
        Kind::Providers => {
            if let Some(id) = previous_id
                && state.providers.iter().any(|p| p.id == id)
                && value.as_ref().and_then(|v| v["id"].as_str()) != Some(id)
                && state.models.iter().any(|m| {
                    m.id.split_once('/')
                        .is_some_and(|(provider, _)| provider == id)
                })
            {
                return Err(Error::Referenced);
            }
            edit_rows(
                &mut state.providers,
                previous_id,
                value,
                |r| &r.id,
                "Expected a provider with string fields id and api_key.",
            )
        }
        Kind::Models => edit_rows(
            &mut state.models,
            previous_id,
            value,
            |r| &r.id,
            "Expected a model with a string id and optional string fields api_base and api_key.",
        ),
        Kind::Mcps => edit_rows(
            &mut state.mcps,
            previous_id,
            value,
            |r| &r.id,
            "Expected an MCP service with id, url, allowed_tools and an optional api_key.",
        ),
        Kind::Keys => edit_key(state, previous_id, value, generate_key),
    }
}

fn edit_rows<T: Serialize + DeserializeOwned>(
    rows: &mut Vec<T>,
    previous_id: Option<&str>,
    value: Option<Value>,
    id: impl Fn(&T) -> &str,
    invalid_fields: &'static str,
) -> Result<Option<Value>, Error> {
    let previous = previous_id
        .map(|name| {
            rows.iter()
                .position(|row| id(row) == name)
                .ok_or(Error::NotFound)
        })
        .transpose()?;
    let Some(mut value) = value else {
        rows.remove(previous.ok_or(Error::NotFound)?);
        return Ok(None);
    };
    if let Some(index) = previous {
        let fields = value
            .as_object_mut()
            .ok_or(Error::InvalidResource(invalid_fields))?;
        if fields
            .remove("has_api_key")
            .is_some_and(|v| !v.is_boolean())
        {
            return Err(Error::InvalidResource("has_api_key must be a boolean."));
        }
        let old = serde_json::to_value(&rows[index]).map_err(|_| Error::Storage)?;
        if !fields.contains_key("api_key")
            && let Some(key) = old.get("api_key").filter(|v| v.is_string())
        {
            fields.insert("api_key".into(), key.clone());
        }
        if let Some(keep) = fields.remove("has_url_query") {
            let previous_url = old.get("api_base").and_then(Value::as_str);
            let base = previous_url
                .and_then(|url| url.split_once('?'))
                .map(|(base, _)| base);
            if keep != Value::Bool(true)
                || base.is_none()
                || base != fields.get("api_base").and_then(Value::as_str)
            {
                return Err(Error::InvalidResource(
                    "To change api_base or its query, omit has_url_query and supply the complete endpoint.",
                ));
            }
            fields.insert("api_base".into(), old["api_base"].clone());
        }
    }
    let row: T =
        serde_json::from_value(value).map_err(|_| Error::InvalidResource(invalid_fields))?;
    if rows
        .iter()
        .enumerate()
        .any(|(i, other)| Some(i) != previous && id(other) == id(&row))
    {
        return Err(Error::AlreadyExists);
    }
    let view = public_row(&row);
    match previous {
        Some(index) => rows[index] = row,
        None => rows.push(row),
    }
    Ok(Some(view))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyInput {
    id: String,
    key: Option<String>,
    #[serde(default)]
    rotate: bool,
}

fn edit_key(
    state: &mut StoredConfig,
    previous_id: Option<&str>,
    value: Option<Value>,
    generate: impl FnOnce() -> String,
) -> Result<Option<Value>, Error> {
    let previous = previous_id
        .map(|id| state.keys.get(id).copied().ok_or(Error::NotFound))
        .transpose()?;
    let Some(value) = value else {
        if state.keys.len() == 1 {
            return Err(Error::Referenced);
        }
        state.keys.remove(previous_id.ok_or(Error::NotFound)?);
        return Ok(None);
    };
    if value.get("key").is_some_and(Value::is_null) {
        return Err(Error::InvalidResource(
            "Omit key to retain or generate it, or supply a nonempty string.",
        ));
    }
    let input: KeyInput = serde_json::from_value(value).map_err(|_| {
        Error::InvalidResource(
            "Expected a client key with id, an optional key and an optional rotate flag.",
        )
    })?;
    if input.rotate && (previous.is_none() || input.key.is_some()) {
        return Err(Error::InvalidResource(
            "To rotate, update an existing key and omit key.",
        ));
    }
    if previous_id != Some(input.id.as_str()) && state.keys.contains_key(&input.id) {
        return Err(Error::AlreadyExists);
    }
    let mut issued = None;
    let digest = match (input.key, previous) {
        (Some(key), _) => client_key_digest(&key).map_err(|_| {
            Error::InvalidResource("key must be nonempty printable ASCII without spaces.")
        })?,
        (None, Some(digest)) if !input.rotate => digest,
        (None, _) => {
            let key = generate();
            let digest = client_key_digest(&key).map_err(|_| Error::Invalid)?;
            issued = Some(key);
            digest
        }
    };
    if state
        .keys
        .iter()
        .any(|(id, value)| Some(id.as_str()) != previous_id && *value == digest)
    {
        return Err(Error::AlreadyExists);
    }
    if let Some(id) = previous_id {
        state.keys.remove(id);
    }
    let mut view = json!({ "id": input.id });
    if let Some(key) = issued {
        view["key"] = Value::String(key);
    }
    state.keys.insert(input.id, digest);
    Ok(Some(view))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacted_model_can_be_edited_without_transferring_its_query() {
        let mut state = StoredConfig::default();
        let endpoint = "https://first.example/v1/messages";
        let url = format!("{endpoint}?token=saved-secret");
        let mut view = edit(
            &mut state,
            Kind::Models,
            None,
            Some(json!({"id": "openlynx/chat", "api_base": url, "api_key":"upstream-key"})),
            || unreachable!(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            view,
            json!({"id": "openlynx/chat", "api_base": endpoint, "has_api_key": true, "has_url_query":true})
        );
        assert_eq!(get(&state, Kind::Models, "openlynx/chat").unwrap(), view);
        assert_eq!(list(&state, Kind::Models), vec![view.clone()]);
        assert!(matches!(
            edit(
                &mut state,
                Kind::Providers,
                Some("openlynx"),
                None,
                || unreachable!()
            ),
            Err(Error::NotFound)
        ));

        let update = |state: &mut StoredConfig, view| {
            edit(
                state,
                Kind::Models,
                Some("openlynx/chat"),
                Some(view),
                || unreachable!(),
            )
        };
        update(&mut state, view.clone()).unwrap();
        assert_eq!(state.models[0].api_base.as_deref(), Some(url.as_str()));
        view["api_base"] = json!("https://another.example/v1/messages");
        assert!(matches!(
            update(&mut state, view.clone()),
            Err(Error::InvalidResource(_))
        ));
        view.as_object_mut().unwrap().remove("has_url_query");
        update(&mut state, view).unwrap();
        assert_eq!(
            state.models[0].api_base.as_deref(),
            Some("https://another.example/v1/messages")
        );
    }

    #[test]
    fn explicit_key_rotation_issues_a_new_secret_once() {
        let mut state = StoredConfig::default();
        edit(
            &mut state,
            Kind::Keys,
            None,
            Some(json!({"id":"editor","key":"old-key"})),
            || unreachable!(),
        )
        .unwrap();
        for (previous, input) in [
            (None, json!({"id":"new","rotate":true})),
            (
                Some("editor"),
                json!({"id":"editor","key":"ambiguous","rotate":true}),
            ),
        ] {
            assert!(
                edit(
                    &mut state,
                    Kind::Keys,
                    previous,
                    Some(input),
                    || unreachable!()
                )
                .is_err()
            );
        }
        let issued = edit(
            &mut state,
            Kind::Keys,
            Some("editor"),
            Some(json!({"id":"editor","rotate":true})),
            || "new-key".into(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(issued["key"], "new-key");
        let keys = state.compile().unwrap().keys;
        assert!(keys.authenticate("old-key").is_err());
        assert!(keys.authenticate("new-key").is_ok());
        assert_eq!(list(&state, Kind::Keys), vec![json!({"id":"editor"})]);
    }

    #[test]
    fn stored_key_rename_keeps_verifier_and_rotation_revokes_old_key() {
        let mut config = StoredConfig::default();
        let mut change = |previous, body| {
            edit(&mut config, Kind::Keys, previous, Some(body), || {
                "newly-generated".into()
            })
        };
        let created = change(None, json!({"id":"first"})).unwrap().unwrap();
        assert_eq!(created["key"], "newly-generated");
        let renamed = change(Some("first"), json!({"id":"renamed"}))
            .unwrap()
            .unwrap();
        assert_eq!(renamed, json!({"id":"renamed"}));
        assert!(
            config
                .compile()
                .unwrap()
                .keys
                .authenticate("newly-generated")
                .is_ok()
        );
        let rotated = edit(
            &mut config,
            Kind::Keys,
            Some("renamed"),
            Some(json!({"id":"renamed","key":"replacement-key"})),
            || unreachable!(),
        )
        .unwrap();
        assert_eq!(rotated, Some(renamed));
        let keys = config.compile().unwrap().keys;
        assert!(keys.authenticate("newly-generated").is_err());
        assert!(keys.authenticate("replacement-key").is_ok());
        assert!(matches!(
            edit(
                &mut config,
                Kind::Keys,
                Some("renamed"),
                None,
                || unreachable!()
            ),
            Err(Error::Referenced)
        ));
    }
}

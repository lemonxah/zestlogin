use crate::connected::{Connected, Shape};
use crate::facts::Facts;
use crate::keyboards;
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::path::Path;
use zestlogin::arrangement::Arrangement;
use zestlogin::users::User;

pub fn facts(folder: &Path, config: &str) -> Facts {
    let shape = |width, height, rate| Shape {
        width,
        height,
        rate: Some(rate),
    };
    let monitor = |name: &str, title: Option<&str>, modes| Connected {
        name: name.into(),
        title: title.map(str::to_owned),
        modes,
        preferred: 0,
    };
    let user = |name: &str, title: &str, id| User {
        id,
        name: name.into(),
        title: title.into(),
        ..User::default()
    };
    Facts {
        folder: folder.join("own"),
        config: config.into(),
        arrangement: Arrangement::parse("DP-2 DP-3 DP-1\n"),
        connected: vec![
            monitor("DP-1", None, vec![shape(1920, 1080, 60)]),
            monitor(
                "DP-3",
                Some("Big One"),
                vec![shape(2560, 1440, 144), shape(1920, 1080, 60)],
            ),
        ],
        layouts: keyboards::parse(
            "! layout\n us English (US)\n! variant\n intl us: English (intl.)\n",
        ),
        fonts: vec!["Fira Sans".into()],
        users: vec![user("sam", "Sam Example", 1000), user("kim", "kim", 1001)],
        owner: 1000,
        session: Some("zestwm".into()),
        films: true,
    }
}

pub fn fields(description: &Json) -> BTreeMap<String, Json> {
    let list = |json: &Json, name: &str| json[name].as_array().unwrap().clone();
    let mut found = BTreeMap::new();
    for page in list(description, "pages") {
        let items = page["items"].as_array().cloned().unwrap_or_default();
        let tabs = items.iter().flat_map(|item| list(item, "tabs"));
        let inside = tabs.flat_map(|tab| list(&tab, "groups"));
        let groups: Vec<Json> = list(&page, "groups").into_iter().chain(inside).collect();
        for group in groups {
            for mut field in list(&group, "fields") {
                field["admin"] = group["admin"].clone();
                let id = field["id"].as_str().unwrap().to_owned();
                assert!(
                    found.insert(id.clone(), field).is_none(),
                    "{id} is there twice"
                );
            }
        }
    }
    found
}

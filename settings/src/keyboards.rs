const LIST: &str = "/usr/share/X11/xkb/rules/evdev.lst";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub value: String,
    pub title: String,
}

pub fn list() -> Vec<Layout> {
    parse(&std::fs::read_to_string(LIST).unwrap_or_default())
}

pub fn join(layout: &str, variant: &str) -> String {
    if variant.is_empty() {
        layout.to_owned()
    } else {
        format!("{layout} {variant}")
    }
}

pub fn parse(text: &str) -> Vec<Layout> {
    let mut part = "";
    let mut found = Vec::new();
    for line in text.lines() {
        if let Some(name) = line.strip_prefix('!') {
            part = name.trim();
            continue;
        }
        let Some((name, title)) = line.trim().split_once(char::is_whitespace) else {
            continue;
        };
        let title = title.trim();
        let layout = match part {
            "layout" if name != "custom" => Layout {
                value: name.to_owned(),
                title: title.to_owned(),
            },
            "variant" => {
                let Some((layout, title)) = title.split_once(':') else {
                    continue;
                };
                Layout {
                    value: join(layout, name),
                    title: title.trim().to_owned(),
                }
            }
            _ => continue,
        };
        found.push(layout);
    }
    found.sort_by_key(|layout: &Layout| layout.title.to_lowercase());
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_and_variants_are_listed() {
        let text = "! model\n  pc105  Generic\n! layout\n  us   English (US)\n  custom  A user-defined layout\n  al   Albanian\n! variant\n  intl   us: English (US, intl.)\n! option\n  grp  Switching\n";
        let found = parse(text);
        let pairs: Vec<_> = found
            .iter()
            .map(|layout| (layout.value.as_str(), layout.title.as_str()))
            .collect();
        assert_eq!(
            pairs,
            [
                ("al", "Albanian"),
                ("us", "English (US)"),
                ("us intl", "English (US, intl.)")
            ]
        );
    }
}

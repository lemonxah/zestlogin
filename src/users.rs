use nix::unistd::Uid;
use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::process::Command;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct User {
    pub name: String,
    pub title: String,
    pub id: u32,
    pub home: PathBuf,
    pub shell: PathBuf,
}

const HOMED: RangeInclusive<u32> = 60001..=60513;
const LONGEST: usize = 256;
const NO_LOGIN: [&str; 3] = ["nologin", "false", "sync"];

pub fn ids(login_defs: &str) -> RangeInclusive<u32> {
    let value = |name: &str, otherwise: u32| {
        login_defs
            .lines()
            .filter_map(|line| line.trim().strip_prefix(name))
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .find_map(|rest| rest.trim().parse().ok())
            .unwrap_or(otherwise)
    };
    value("UID_MIN", 1000)..=value("UID_MAX", 60000)
}

pub fn parse(passwd: &str, ids: &RangeInclusive<u32>, hidden: &[String]) -> Vec<User> {
    let mut users: Vec<User> = passwd
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(':');
            let name = fields.next()?.to_owned();
            let id = fields.nth(1)?.parse().ok()?;
            let title = fields.nth(1)?.split(',').next()?.trim().to_owned();
            let home = fields.next()?.into();
            let shell = PathBuf::from(fields.next()?.trim());
            let refuses = shell
                .file_name()
                .is_some_and(|file| NO_LOGIN.iter().any(|no| file == *no));
            let is_a_person = ids.contains(&id) || HOMED.contains(&id);
            (!name.is_empty() && is_a_person && !refuses && !hidden.contains(&name)).then(|| User {
                title: if title.is_empty() {
                    name.clone()
                } else {
                    title
                },
                name,
                id,
                home,
                shell,
            })
        })
        .collect();
    users.sort_by(|a, b| a.id.cmp(&b.id).then_with(|| a.name.cmp(&b.name)));
    users.dedup_by(|a, b| a.name == b.name);
    users
}

impl User {
    pub fn typed(name: &str) -> Option<Self> {
        let name = name.trim();
        let fits = |letter: char| !letter.is_control() && letter != ':' && letter != '/';
        (!name.is_empty() && name.len() < LONGEST && name.chars().all(fits)).then(|| Self {
            name: name.to_owned(),
            title: name.to_owned(),
            ..Self::default()
        })
    }
}

pub fn own() -> Result<User, String> {
    let account = nix::unistd::User::from_uid(Uid::current())
        .map_err(|error| error.to_string())?
        .ok_or("this user has no account")?;
    let full = account.gecos.to_string_lossy();
    let title = full.split(',').next().unwrap_or_default().trim();
    Ok(User {
        title: if title.is_empty() {
            account.name.clone()
        } else {
            title.to_owned()
        },
        id: account.uid.as_raw(),
        home: account.dir,
        shell: account.shell,
        name: account.name,
    })
}

pub fn list(hidden: &[String]) -> Vec<User> {
    let passwd = Command::new("getent")
        .arg("passwd")
        .output()
        .ok()
        .filter(|output| !output.stdout.is_empty())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .or_else(|| std::fs::read_to_string("/etc/passwd").ok())
        .unwrap_or_default();
    let login_defs = std::fs::read_to_string("/etc/login.defs").unwrap_or_default();
    parse(&passwd, &ids(&login_defs), hidden)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWD: &str = "root:x:0:0::/root:/usr/bin/bash
nobody:x:65534:65534:Kernel Overflow User:/:/usr/bin/nologin
greeter:x:952:952:greetd greeter user:/:/bin/bash
sam:x:1001:1001:Sam Example,Room 1,,:/home/sam:/usr/bin/fish
homed:x:60001:60001::/home/homed:/usr/bin/bash
container:x:60600:60600::/home/container:/usr/bin/bash
alex:x:1000:1000::/home/alex:/usr/bin/zsh
backup:x:1002:1002::/home/backup:/usr/bin/nologin
broken line
";

    #[test]
    fn people_are_listed_and_system_accounts_are_not() {
        let users = parse(PASSWD, &(1000..=60000), &[]);
        let names: Vec<_> = users.iter().map(|user| user.name.as_str()).collect();
        assert_eq!(names, ["alex", "sam", "homed"]);
    }

    #[test]
    fn the_title_is_the_full_name_or_the_login_name() {
        let users = parse(PASSWD, &(1000..=60000), &[]);
        assert_eq!(users[0].title, "alex");
        assert_eq!(users[1].title, "Sam Example");
        assert_eq!(users[1].shell, PathBuf::from("/usr/bin/fish"));
    }

    #[test]
    fn hidden_users_are_left_out() {
        let users = parse(PASSWD, &(1000..=60000), &["alex".into()]);
        assert!(users.iter().all(|user| user.name != "alex"));
    }

    #[test]
    fn a_typed_name_is_checked() {
        let typed = |name| User::typed(name).map(|user| user.name);
        assert_eq!(typed(" sam ").as_deref(), Some("sam"));
        assert_eq!(typed("sam@example.org").as_deref(), Some("sam@example.org"));
        assert_eq!(typed("EXAMPLE\\sam").as_deref(), Some("EXAMPLE\\sam"));
        for wrong in ["", "  ", "../sam", "sam:x", "sam\nolga"] {
            assert_eq!(typed(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn the_range_of_ids_is_read() {
        assert_eq!(
            ids("# UID_MIN 5\nUID_MIN\t\t 500\nSYS_UID_MAX 999\nUID_MAX 700\n"),
            500..=700
        );
        assert_eq!(ids(""), 1000..=60000);
    }
}

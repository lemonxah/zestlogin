use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use zbus::fdo::DBusProxy;
use zbus::{Connection, Proxy, connection};

const NAME: &str = "org.zest.Login";
const PATH: &str = "/org/zest/Settings1";
const INTERFACE: &str = "org.zest.Settings1";

struct Bus {
    daemon: Child,
    address: String,
}

impl Bus {
    fn start(folder: &Path) -> Self {
        let services = folder.join("services");
        std::fs::create_dir(&services).unwrap();
        let service = include_str!("../../data/org.zest.Login.service");
        let program = env!("CARGO_BIN_EXE_zestlogin-settings");
        let service = service.replace("/usr/lib/zestlogin/settings", program);
        std::fs::write(services.join("org.zest.Login.service"), service).unwrap();
        let config = format!(
            "<busconfig><type>session</type><listen>unix:path={}</listen><servicedir>{}</servicedir>\
             <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
             <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>",
            folder.join("bus").display(),
            services.display(),
        );
        let file = folder.join("bus.conf");
        std::fs::write(&file, config).unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", file.display()))
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim().to_owned();
        Self { daemon, address }
    }

    async fn connect(&self) -> Connection {
        let bus = connection::Builder::address(self.address.as_str()).build();
        bus.await.unwrap()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

#[tokio::test]
async fn the_service_is_started_by_the_bus_and_answers() {
    let folder = tempfile::tempdir().unwrap();
    let bus = Bus::start(folder.path());
    let bus = bus.connect().await;
    let names = DBusProxy::new(&bus).await.unwrap();
    let name = zbus::names::BusName::try_from(NAME).unwrap();
    assert!(!names.name_has_owner(name.clone()).await.unwrap());

    let settings = Proxy::new(&bus, NAME, PATH, INTERFACE).await.unwrap();
    let text: String = settings.call("Describe", &()).await.unwrap();
    assert!(names.name_has_owner(name).await.unwrap());
    let description: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(description["protocol"], 1);
    assert_eq!(description["pages"].as_array().unwrap().len(), 4);

    for (method, words, reason) in [
        (
            "Apply",
            "{\"session-folders\": []}",
            "session-folders is not a setting",
        ),
        (
            "Apply",
            "{\"own.background\": \"wall.png\"}",
            "the full path",
        ),
        ("Apply", "{\"clock\": \"%Q\"}", "not a time format"),
        ("Apply", "[]", "invalid type"),
        ("Run", "other", "other is not an action"),
    ] {
        let error = settings.call::<_, _, ()>(method, &words).await.unwrap_err();
        assert!(
            error.to_string().contains(reason),
            "{method} {words}: {error}"
        );
    }
}

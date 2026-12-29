%global debug_package %{nil}
%{!?cargo_target:%global cargo_target target}

Name:           zestlogin
Version:        0.1.2
Release:        1%{?dist}
Summary:        Login service with a graphical login screen

License:        MIT
URL:            https://github.com/lemonxah/zestlogin
Source0:        %{name}-%{version}.tar.gz

BuildRequires:  rust >= 1.97
BuildRequires:  cargo >= 1.97
BuildRequires:  gcc
BuildRequires:  libinput-devel
BuildRequires:  libseat-devel
BuildRequires:  libxkbcommon-devel
BuildRequires:  mesa-libgbm-devel
BuildRequires:  pam-devel
BuildRequires:  pkg-config
BuildRequires:  selinux-policy-devel
BuildRequires:  systemd-devel
BuildRequires:  systemd-rpm-macros
BuildRequires:  wayland-devel

Requires:       fontconfig
Requires:       libglvnd-egl
Requires:       libglvnd-gles
Requires:       libwayland-client
Requires:       libwayland-egl
Requires:       mesa-dri-drivers
Requires:       pam
Requires:       polkit
Requires:       systemd-pam
Requires:       xkeyboard-config
%{?selinux_requires}
%{?systemd_requires}
Recommends:     /usr/bin/ffmpeg
Recommends:     accountsservice
Recommends:     bubblewrap
Recommends:     mesa-vulkan-drivers
Recommends:     vulkan-loader
Suggests:       espeak-ng
Suggests:       fprintd-pam
Suggests:       gnome-keyring-pam
Suggests:       pam-kwallet
Suggests:       xorg-x11-server-Xorg
Suggests:       zestsecrets
Suggests:       zestshell
Suggests:       zestterm

%description
The service checks the password with PAM and starts Wayland sessions. The same
screen locks a running session with "zestlogin lock". Installing the package
does not change the login manager.

%package -n zestsecrets
Summary:        Keyring that is unlocked by logging in
Requires:       dbus
Requires:       pam
Requires:       pinentry
%{?systemd_requires}
Recommends:     polkit
Suggests:       zestlogin

%description -n zestsecrets
Programs use it through org.freedesktop.secrets, the interface of libsecret. A
PAM module unlocks it with the login password when the login service uses it, as
zestlogin does. It is started for every user who logs in.

%prep
%autosetup -n %{name}-%{version}

%build
export CARGO_TARGET_DIR=%{cargo_target}
export RUSTFLAGS="${RUSTFLAGS/-Cdebuginfo=2/-Cdebuginfo=0}"
cargo build --workspace --release --locked

%install
ZESTLOGIN_PAM=fedora pkg/stage.sh %{buildroot}%{_prefix} %{cargo_target}/release
ZESTSECRETS_MODULES=%{_lib}/security pkg/stage-zestsecrets.sh %{buildroot}%{_prefix} %{cargo_target}/release
install -Dm644 data/selinux/zestlogin.cil %{buildroot}%{_datadir}/selinux/packages/targeted/zestlogin.cil

%pre
%selinux_relabel_pre -s targeted

%post
%systemd_post zestlogin.service
%selinux_modules_install -s targeted %{_datadir}/selinux/packages/targeted/zestlogin.cil

%posttrans
%selinux_relabel_post -s targeted

%preun
%systemd_preun zestlogin.service

%postun
%systemd_postun zestlogin.service
if [ $1 -eq 0 ]; then
    %selinux_modules_uninstall -s targeted zestlogin
    %selinux_relabel_post -s targeted
fi

%files
%license LICENSE
%{_docdir}/zestlogin
%{_bindir}/zestlogin
%{_prefix}/lib/zestlogin
%{_prefix}/lib/pam.d/zestlogin
%{_prefix}/lib/pam.d/zestlogin-autologin
%{_prefix}/lib/pam.d/zestlogin-fingerprint
%{_prefix}/lib/pam.d/zestlogin-greeter
%{_prefix}/lib/pam.d/zestlogin-kwallet
%{_prefix}/lib/pam.d/zestlogin-lock
%{_unitdir}/zestlogin.service
%{_sysusersdir}/zestlogin.conf
%{_tmpfilesdir}/zestlogin.conf
%{_datadir}/dbus-1/services/org.zest.Login.service
%{_datadir}/polkit-1/actions/org.zest.Login.policy
%{_datadir}/selinux/packages/targeted/zestlogin.cil
%{_datadir}/zestlogin
%{_datadir}/zestshell/settings/zestlogin.toml

%files -n zestsecrets
%license LICENSE
%{_docdir}/zestsecrets
%{_bindir}/zestsecrets
%{_libdir}/security/pam_zestsecrets.so
%{_userunitdir}/zestsecrets.service
%{_userunitdir}/zestsecrets.socket
%{_userunitdir}/default.target.wants/zestsecrets.service
%{_userunitdir}/sockets.target.wants/zestsecrets.socket
%{_datadir}/dbus-1/services/org.freedesktop.impl.portal.desktop.zestsecrets.service
%{_datadir}/dbus-1/services/org.zest.Secrets.service
%{_datadir}/polkit-1/actions/org.zest.Secrets.policy
%{_datadir}/xdg-desktop-portal/portals/zestsecrets.portal
%{_datadir}/zestshell/settings/zestsecrets.toml

# zestlogin

Login service with a graphical login screen. The service runs as root, checks the password with PAM and starts the session. The login screen runs on Wayland as the system user `zestlogin`, in a compositor that is part of zestlogin. It does not depend on the desktops that are installed. The same screen can [lock a running session](#lock-the-screen).

This repository also has [zestsecrets](zestsecrets/README.md), a keyring that is unlocked by logging in. zestlogin works without it.

## Requirements

- systemd with logind
- PAM. There are PAM files for Arch Linux, for Debian and Ubuntu, and for Fedora in `data/pam`. `just install-files` takes the ones that fit the files in `/etc/pam.d`. Other distributions need their own `/etc/pam.d/zestlogin`, `/etc/pam.d/zestlogin-greeter` and `/etc/pam.d/zestlogin-lock`
- A graphics driver with kernel mode setting and GBM. Mesa and the NVIDIA driver have both
- libinput, libseat and libxkbcommon
- polkit, for the restart, shut down and suspend buttons, and for changes in the settings app
- ffmpeg and bubblewrap, only for GIFs and videos as background
- fprintd with its PAM module, only for fingerprints
- espeak-ng or speech-dispatcher, only for speech
- Xorg, only for X11 sessions

Ubuntu 24.04 does not let `bwrap` work for normal users, so GIFs and videos do not play as background. Ubuntu has a profile that allows it:

```
sudo apt install apparmor-profiles
sudo cp /usr/share/apparmor/extra-profiles/bwrap-userns-restrict /etc/apparmor.d/
sudo systemctl reload apparmor
```

## Install

The packages are on the [releases page](https://github.com/lemonxah/zestlogin/releases). All are for x86_64. `zestsecrets` is the keyring and can be left out.

| System | How |
| --- | --- |
| Arch Linux | The packages `zestlogin` and `zestsecrets` in the AUR |
| Ubuntu 24.04 and 26.04 | `sudo add-apt-repository ppa:lemonxah/tools && sudo apt install zestlogin zestsecrets` |
| Debian 12, Ubuntu 22.04 and newer | `sudo apt install ./zestlogin_*-debian12_amd64.deb ./zestsecrets_*-debian12_amd64.deb` |
| Debian 13, Ubuntu 24.04 and newer | `sudo apt install ./zestlogin_*-debian13_amd64.deb ./zestsecrets_*-debian13_amd64.deb` |
| Fedora | `sudo dnf install ./zestlogin-*.rpm ./zestsecrets-*.rpm` |
| Without a package manager | Unpack `zestlogin-*-linux-x86_64.tar.xz` and run `sudo ./install.sh`, which installs both into `/usr`. `sudo ./uninstall.sh` removes them. Needs glibc 2.35 or newer |

There is no AppImage: the login service runs as root from systemd and needs files in `/usr`, `/etc` and the PAM folder.

From source on Arch Linux. This builds both packages and installs them with pacman:

```
just install
```

`just uninstall` removes them. On other distributions, copy the files to `/usr`:

```
just build
sudo just install-files
```

Installing does not change the login manager. To replace the current one:

```
sudo systemctl disable $(basename $(readlink /etc/systemd/system/display-manager.service))
sudo systemctl enable zestlogin
```

It is used from the next start. To go back, disable zestlogin and enable the earlier service.

- The system has to start in graphical mode. Fedora Server and minimal installations start in text mode: `sudo systemctl set-default graphical.target`
- On Fedora, the package adds SELinux rules, which label the program as a login manager and allow it to set up the terminal. Without a package manager, `install.sh` adds them
- On Debian and Ubuntu, also run `echo /usr/bin/zestlogin | sudo tee /etc/X11/default-display-manager`. Otherwise the next update of GDM, LightDM or SDDM enables that one again. To go back to GDM there, run `echo /usr/sbin/gdm3 | sudo tee /etc/X11/default-display-manager` and `sudo dpkg-reconfigure gdm3`

## Try it

`zestlogin demo` shows the login screen in a window. The password is `demo`. Nothing is started. `zestlogin demo --layout tiles` shows it with another [layout](#layout).

## Keys

| Key | Action |
| --- | --- |
| Enter | Log in |
| Escape | Clear the password, close the session list, go back to the last user or to the locked session |
| F1 | Switch [speech](#speech) on or off |
| F2 | Next session |
| F3 | Next user. On the lock screen: [switch the user](#switch-the-user) |
| F4 | Arrange the monitors |
| F5 | Next keyboard layout, when there is more than one |
| F6 | Show or hide the keyboard on the screen |
| F7 | Show or hide the password |
| F8 | Switch "Other user" on or off, where the name of a user who is not in the list is typed. It is off when the login screen starts, unless no user is listed |
| F10 | Suspend |
| F11, twice | Restart |
| F12, twice | Shut down |

The status buttons show the layout of the keyboard and, on laptops, the charge of the battery. Buttons do the same as the keys.

The keyboard on the screen appears after a touch. With a mouse, press F6 or its button. A touch screen belongs to the monitor that udev names in `WL_OUTPUT`, otherwise to the built-in one, otherwise to the one with the password field.

When a session ends within 5 seconds, crashes, or fails within a minute, the login screen says so. What the session has written is in the journal: `journalctl -t zestlogin-session`.

## Arrange the monitors

F4 or the button with two monitors shows the arrangement on every monitor, with the number and the name of that monitor. It is there when more than one monitor is connected.

| Key | Action |
| --- | --- |
| Arrow keys | Move the highlighted monitor |
| Tab, a number, a click | Highlight another monitor |
| Enter | Save |
| Escape, F4 | Leave without saving |

The arrangement is used at once and kept in `/var/lib/zestlogin/state/monitors`, with one line for each row of monitors. A monitor that is not connected keeps its place. Without this file, the monitors are in one row, sorted by name. The arrangement is for all users and does not change the monitors of the desktop.

## Lock the screen

```
zestlogin lock
```

This locks the running session of your user with the login screen: the same layout, background, colours, picture, effects, clock and main monitor. It runs as your user, does not need the login service and ends when the session is unlocked. Bind it to a key. In a Lua configuration of Hyprland:

```lua
hl.bind("SUPER + L", hl.dsp.exec_cmd("zestlogin lock"))
```

It works in compositors with `ext-session-lock-v1`, `wp-viewporter` and `xdg-output`, and is tested with Hyprland. If the compositor refuses the lock, for example because the screen is already locked, it ends with an error and changes nothing.

While the screen is locked, `LockedHint` of the session is set in systemd-logind. `loginctl show-session` shows it, and other programs can read it.

Differences from the login screen:

- Only your user is shown, and the name of the session cannot be changed
- F4 and its button are left out. The compositor of the session arranges the monitors
- F5 is left out. The compositor of the session changes the layout, and the lock screen shows which one is used
- Enter without a password does nothing. On the login screen it counts as a wrong password

[zestshell](https://github.com/lemonxah/zestshell) can dim, lock and turn off the screens when nothing is used, and locks before the computer sleeps and after `loginctl lock-session`. Its page Idle is in the same section of the settings app. Without zestshell, use hypridle with this `~/.config/hypr/hypridle.conf`:

```
general {
    lock_cmd = zestlogin lock
    before_sleep_cmd = loginctl lock-session
    inhibit_sleep = 3
}

listener {
    timeout = 600
    on-timeout = loginctl lock-session
}
```

If `zestlogin lock` crashes or is killed, the session stays locked. Hyprland then shows how to open it from a text console. To be able to start `zestlogin lock` again from there instead, set `misc.allow_session_lock_restore` to `true`.

## Switch the user

```
zestlogin switch
```

This locks the running session and shows a login screen on another console, from `tty7` to `tty12`. F3 or the button with two people on the lock screen does the same. Escape goes back.

A user who logs in and already has a session gets that session back, without a second password. This is also the case for the session that was locked. When the shown session ends, the login screen or the session from which it was started is shown.

It needs the login service and works on the first seat. Text consoles are not locked.

## Fingerprint

When `pam_fprintd.so` is installed and the user has enrolled a finger with `fprintd-enroll`, the login screen and the lock screen take the finger and the password at the same time. A login screen or lock screen on a console that is not shown takes no finger. `fingerprint = false` switches this off. The rules are in `/usr/lib/pam.d/zestlogin-fingerprint`. An `/etc/pam.d/zestlogin-fingerprint` is used instead, also with other modules that need no typing. After three refusals, which with `pam_fprintd` are nine wrong fingers, only the password is taken until the next login or lock.

If `pam_fprintd.so` is also in the common rules of the system, such as `/etc/pam.d/system-auth`, take it out there. Otherwise the password is asked only after the finger.

## Log in automatically

```toml
[autologin]
user = "me"
session = "hyprland"
```

The user is logged in once after each start of the computer. After logging out, the login screen is shown. `session` is the name of a file in a session folder without `.desktop`, with `x11:` in front for X11 sessions. Without it, the last session of the user is started. `root` is not logged in. Anyone who starts the computer can use the account. For the keyring, see [Keyrings](#keyrings).

## Several seats

A seat is a monitor with its own keyboard and mouse. zestlogin shows a login screen on each seat that has a graphics card. This attaches a second graphics card and a keyboard to a new seat:

```
loginctl seat-status seat0
sudo loginctl attach seat1 /sys/devices/…/drm/card1
sudo loginctl attach seat1 /sys/devices/…/usb1/1-2
```

If the seat does not appear, restart the computer. `sudo loginctl flush-devices` undoes all of it. Other seats have no text consoles, so they have no user switching, no text login and no console sessions.

## Speech

F1 reads the login screen and the lock screen aloud: the user, the session, what the field is for, messages and the result. It says that a letter was typed, not which one. `speech = true` starts with it. It needs `espeak-ng` or `spd-say`.

## Languages

The language of the system in `LANG` or `/etc/locale.conf` is used, for the texts and for the date. There are Afrikaans, Chinese, Czech, Danish, Dutch, English, French, German, Italian, Japanese, Polish, Portuguese, Russian, Spanish, Swedish, Turkish and Ukrainian. `language = "de"` sets another one. Messages of PAM are in the language of PAM. The translations have not been checked by native speakers. They are in `data/languages`.

## Layout

The login screen and the lock screen of a user have the same layout. Each user sets their own. It needs no root access:

```
zestlogin look --layout side-panel
zestlogin look --panels solid
```

| `--layout` | Meaning |
| --- | --- |
| `classic`, the default | One panel at the left with everything in it |
| `centre` | The password in the middle, below the clock |
| `side-panel` | A panel at the left over the whole height, the clock at the right |
| `dock` | A bar at the lower edge |
| `tiles` | A tile for each part |
| `corners` | The clock, the password, the status and the session in the four corners |
| `big-clock` | The hours above the minutes at the left, the password at the right |
| a TOML file | A layout of your own, see below |
| `own` | The last layout of your own |

`--panels frosted` lets the background shine through the panels, `--panels solid` does not.

On an upright screen, all built-in layouts except `classic` are shown as `centre`. The same happens in a window that is too narrow for them.

### A layout of your own

```
zestlogin design
```

This opens a window with the login screen of your user. Parts are moved and resized with the pointer, or with the numbers at the right. The window has every built-in layout as a start, shows the lock screen and other shapes of screens, and saves the layout for your user with "Save and use". Choosing a built-in layout later does not delete it.

| Input | Action |
| --- | --- |
| Drag | Move a part, or resize it at its edges. A panel takes the parts on it along |
| Shift and drag | Move a panel alone |
| Alt and drag | Do not snap to the edges and middles of other parts |
| Arrow keys | Move the part by 1, with Shift by 10 |
| Delete | Remove the part |
| Ctrl+Z, Ctrl+Shift+Z | Undo, redo |
| Ctrl+S | Save and use |

The layout is a TOML file. It can also be written by hand and used on another computer:

```
zestlogin layout corners > mine.toml
zestlogin demo --layout mine.toml
zestlogin look --layout mine.toml
zestlogin layout own > backup.toml
```

`zestlogin demo --layout` reads the file again whenever it changes. A mistake is written to the terminal, and the last correct version stays.

```toml
name = "Workshop"

[password]
place = { left = 80, bottom = 90, width = 460, height = 56 }

[user-name]
place = { left = 80, bottom = 156, width = 460, height = 36 }
align = "left"

[clock]
place = { right = 80, top = 60, width = 800, height = 260 }
align = "right"
size = 180
weight = "light"

[[panels]]
place = { left = 40, bottom = 40, width = 540, height = 220 }
radius = 24
opacity = 0.74

[[texts]]
text = "Please log out in the evening"
place = { right = 80, bottom = 60, width = 700, height = 40 }
align = "right"
size = 24
colour = "muted"
```

All numbers are for a screen that is 1080 high. On other screens everything grows or shrinks with the height.

A `place` has a `width` and a `height`, and says which edges of the screen it keeps its distance to:

| Keys | Position |
| --- | --- |
| `left` or `right`, `top` or `bottom` | Distance to this edge |
| `left` and `right`, `top` and `bottom` | Distance to both edges. The width or height then follows from it |
| neither | In the middle, moved by `x` or `y` |

| Part | Other keys |
| --- | --- |
| `password` | Required. `pill = true` gives it round ends |
| `messages` | `align`, `size`. Wrong password, Caps Lock and others. Without it they are below the password |
| `picture` | None |
| `user-name` | `align`, `size` |
| `users` | `align`, `names = true` for names below the pictures. The other users, on the login screen |
| `clock` | `align`, `size`, `date-size`, `weight`, `two-lines = true` for the hours above the minutes |
| `small-clock` | `align`, `size`. Shown while the keyboard on the screen covers the clock |
| `status` | `align`, `names`. Battery, other user, speech, keyboard layout and keyboard on the screen |
| `session` | `box = true` draws a box behind the name |
| `power` | `align`, `names`. Monitors, suspend, restart and shut down |
| `keyboard` | None. Where the keyboard on the screen opens |
| `panels`, up to 24 | `radius`, `opacity` from 0 to 1, `border` |
| `texts`, up to 12 | `text`, `align`, `size`, `weight`, `colour`: `text`, `muted` or `accent` |

- `align` is `left`, `centre` or `right`. `status` and `power` also take `spread`
- `weight` is `light`, `normal`, `medium` or `bold`
- A panel is not shown while everything on it is hidden, such as the other users on the lock screen
- A part that is left out is not shown. Its [keys](#keys) still work, so F3 chooses another user without `users`
- `least-width` is the width that the layout needs at a height of 1080. On narrower screens everything shrinks. The default is 1400
- On an upright screen the layout is used only with `upright = true`, otherwise `centre` is shown
- The password field is at least 120 wide and 30 high and always whole on the screen. Where it does not fit, `classic` is shown
- A layout changes where the parts are and how they look. The colours come from the theme, see below

## Background, colours and picture

Each user sets their own. It needs no root access:

```
zestlogin look --background wallpaper.png --theme colours.toml --picture me.png
zestlogin look --clear
```

`--clear` removes everything that was set with `zestlogin look`, also the layout of your own.

A background is a JPEG, PNG or WebP picture, a GIF, or a video (MP4, MOV, MKV, WebM, AVI, MPEG-TS, Ogg). GIFs and videos are repeated without sound. They need `ffmpeg` and `bubblewrap`.

One background can cover all monitors, or each monitor can have its own:

```
zestlogin look --background wide.mp4 --fit spread
zestlogin look --background wallpaper.png --fit repeat
zestlogin look --monitor DP-2 left.png --monitor DP-3 middle.mp4 --monitor DP-1 right.gif
```

| `--fit` | Meaning |
| --- | --- |
| `auto`, the default | `spread` if the shape of the background is closer to that of all monitors together than to that of the main monitor, otherwise `repeat` |
| `spread` | One background over all monitors |
| `repeat` | The whole background on each monitor |

A background fills its area. What does not fit is cut off evenly at both sides. For three monitors of 1920x1080, 2560x1440 and 1920x1080 in a row, a background of 6400x1440 is not cut.

`--background` and `--monitor` replace all backgrounds that were set before. With both in one command, `--background` is for the monitors that are not named.

Effects are drawn in front of the background and react to the pointer:

```
zestlogin look --ripples --falling leaves --amount 2 --wind 1.5
zestlogin look --gas --particles
```

| Option | Meaning |
| --- | --- |
| `--ripples` | The pointer makes waves in the background. This needs a background |
| `--gas` | The pointer leaves gas that swirls and fades. A click makes a cloud |
| `--particles` | The pointer leaves glowing particles. A click makes more. With `--gas`, the gas carries them |
| `--falling` | `none`, `leaves`, `petals`, `roses`, `blossoms`, `bamboo`, `feathers`, `seeds`, `butterflies`, `bubbles`, `snow`, `rain` or `fireflies`. The pointer blows them away |
| `--amount` | How much falls, and how much gas and how many particles there are, from 0 to 4. The default is 1 |
| `--wind` | How strong the wind is, from 0 to 3. The default is 1 |

They replace the effects that were set before. Without them, the effects stay as they are.

Gas and particles have the colours `accent` and `accent-second` of the theme. Without `accent-second`, a mix of `accent` and `danger` is used. Nothing is drawn while the pointer rests and the trail is gone.

The files are copied to `/var/lib/zestlogin/users/<name>`, as is the layout. Without `--picture`, the picture in `/var/lib/AccountsService/icons` is used.

The theme is a TOML file. Every key is optional and other keys are ignored, so a theme of zestfiles can be used:

```toml
background = "#101216"
surface = "#1a1d23"
surface-raised = "#282c34"
text = "#e8eaee"
text-muted = "#b0b6c2"
accent = "#8cc4ff"
accent-second = "#d5b2cc"
accent-text = "#06233d"
border = "#454b57"
warning = "#ffc46b"
danger = "#ffa8a3"
```

## Settings app

The settings app of [zestshell](https://github.com/lemonxah/zestshell) shows the settings of zestlogin as "Login & Lock". `zestshell-settings zestlogin` opens them. zestlogin works without it.

- Your own layout, background, effects, colours and picture, as with `zestlogin look`. They need no password. A preview shows them on your monitors before they are applied. "Try it in a window" shows the saved look, and its password is `demo`. "Your own layout" opens the window of `zestlogin design`.
- With several monitors, the background is one for each, the same on all, one across all, or depends on its shape. A change from one for each to another way removes the backgrounds of the single monitors. If there is no common background, that of the largest monitor is then used.
- For all users: the layout and the panels for users who have not chosen them, the arrangement, mode, scale and rotation of the monitors, the keyboard layout, Num Lock, the time, the language, the font, the users that are listed, automatic login, fingerprints, speech, the power buttons, and when the monitors are switched off. They are saved in `/etc/zestlogin/config.toml` and need the password of an administrator. Of these, the lock screen uses the monitor of the password field, the backgrounds of the monitors, the time, the language, the font, fingerprints, speech and its own power buttons. Comments and other keys in the file are kept.

The settings are described and changed by `/usr/lib/zestlogin/settings`, a program that D-Bus starts as `org.zest.Login` on the session bus of the user. It ends after 30 seconds without use. Changes for all users go to `zestlogin configure`, which polkit starts as root for administrators.

If "Login & Lock" is not in the list after the installation, log in again or run:

```
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig
```

## Configuration

`/etc/zestlogin/config.toml`. Every key is optional. A file with a mistake is ignored and the mistake is written to the journal.

| Key | Default | Meaning |
| --- | --- | --- |
| `monitor` | the largest one | Name of the monitor with the password field, such as `"DP-3"` |
| `monitors` | none | Mode, scale, rotation and background of a monitor, see below |
| `keyboard` | that of the system | Keyboard layout, see below |
| `screen-keyboard` | `"auto"` | The keyboard on the screen: `"auto"` after a touch, `"always"` or `"never"` |
| `screen-off-after` | `300` | Seconds without use after which the login screen switches the monitors off. `0` is never. The lock screen does not use it |
| `language` | that of the system | Language, such as `"de"` |
| `speech` | `false` | Read the screen aloud |
| `fingerprint` | `true` | Take a finger when a reader is set up |
| `power-buttons` | all three | Buttons and keys of the login screen: `"suspend"`, `"restart"`, `"shut-down"` |
| `lock-power-buttons` | all three | The same for the lock screen |
| `autologin` | none | User who is logged in at the start, see [Log in automatically](#log-in-automatically) |
| `layout` | `"classic"` | Layout for users who have not chosen one: a name as for `--layout` above, or the full path of a TOML file that the user `zestlogin` can read |
| `panels` | `"frosted"` | Panels for users who have not chosen them: `"frosted"` or `"solid"` |
| `background` | `/usr/share/backgrounds/zest/lime-peel.jpg` of `zest-wallpapers`, if it is installed | Background for users who have not set one: a picture, GIF or video. `""` is no background |
| `background-fit` | `"auto"` | `"auto"`, `"spread"` or `"repeat"`, as for `--fit` above |
| `effects` | none | Effects for users who have not set them, see below |
| `theme` | none | Colours for users who have not set them |
| `font` | `"Fira Sans"` | Font family |
| `clock` | `"%H:%M"` | Format of the time |
| `date` | `"%A, %-d %B"` | Format of the date |
| `hidden-users` | `[]` | Users that are not shown. They can still type their name |
| `other-users` | `true` | Whether F8 and its button are there to type a name |
| `session-folders` | the `wayland-sessions` folders | Where Wayland sessions are looked for |
| `x11-session-folders` | the `xsessions` folders | Where X11 sessions are looked for |
| `console-session-folders` | `/etc/zestlogin/console-sessions`, `/usr/share/zestlogin/console-sessions` | Where console sessions are looked for |

The file is read each time the login screen starts. An example:

```toml
monitor = "DP-3"

[monitors.DP-3]
mode = "2560x1440@120"
scale = 1.25
rotation = 90
background = "/usr/share/backgrounds/middle.png"

[keyboard]
layout = "us"
variant = "intl"
model = "pc105"
options = "caps:escape"
num-lock = true

[effects]
ripples = true
gas = true
particles = true
falling = "snow"
amount = 1.0
wind = 1.0
```

Tables such as `[monitors.DP-3]` come after the other keys. Each key in them is optional:

- `mode` is one of the modes of the monitor. Without a rate, the highest one is used. Without a mode, or when the monitor does not have it, its preferred mode is used
- `scale` is between 0.5 and 4
- `rotation` is how far the monitor is turned clockwise: 0, 90, 180 or 270 degrees
- `background` is the background of this monitor for users who have not set one
- `keyboard` takes the names of xkeyboard-config. `layout = "us,ru"` has two layouts, which F5 switches. Without `layout`, the settings of the system are used: `/etc/vconsole.conf`, `/etc/default/keyboard` or `/etc/X11/xorg.conf.d/00-keyboard.conf`, and `us` if there are none. Without `num-lock`, Num Lock stays as it is
- `effects` takes the same values as the options of `zestlogin look`. `ripples`, `gas` and `particles` are `true` or `false`

The names of the monitors are in `/sys/class/drm`, after `card0-` or `card1-`.

When the graphical login screen fails twice, or shows nothing for 30 seconds, a text login is shown on the same console. It starts the login shell.

The rules for logging in are in `/usr/lib/pam.d/zestlogin`. To change them, copy the file to `/etc/pam.d/zestlogin`. `zestlogin-autologin`, `zestlogin-fingerprint` and `zestlogin-kwallet` in the same folder include it. On Debian and Ubuntu they have copies of its lines instead, because PAM there does not find included files in `/usr/lib/pam.d`, so change them too.

## Keyrings

A keyring is unlocked with the login password when it is installed and has the same password.

| Keyring | Condition |
| --- | --- |
| zestsecrets | `zestsecrets` is installed |
| GNOME Keyring | `gnome-keyring` is installed |
| KWallet | `kwallet-pam` is installed, and the user has a `kwalletrc` without `Enabled=false`, or wallets in `~/.local/share/kwalletd` |

KWallet also needs `/usr/lib/pam_kwallet_init` to run inside the session. Plasma does this itself. In other desktops, add it to the programs that start with the session.

One program at a time provides `org.freedesktop.secrets`, which is where programs look for passwords. With more than one keyring, disable those that are not wanted.

After a login without a password, with a fingerprint or an automatic one, the keyrings stay locked. zestsecrets can be unlocked at such logins too: [`zestsecrets passwordless on`](zestsecrets/README.md#login-without-a-password).

The password on the lock screen also unlocks zestsecrets, when it was locked while the session was running. A fingerprint on the lock screen does not.

## Console sessions

A console session runs a program on the text console, without a desktop. The login screen returns when the program ends. Console sessions are listed after the Wayland sessions.

`zestterm-tty` is listed when [zestterm](https://github.com/lemonxah/zestterm) is installed. To add another program, put a file such as `/etc/zestlogin/console-sessions/shell.desktop` there:

```
[Desktop Entry]
Name=Shell
Exec=bash -l
```

To hide `zestterm-tty`, put a `zestterm-tty.desktop` with `Hidden=true` below `[Desktop Entry]` into the same folder.

## X11 sessions

When `Xorg` is installed, the sessions in `/usr/share/xsessions` are listed after the Wayland sessions. The X server runs as the user and accepts only programs of that user. Before the session starts, `~/.xprofile` is read by the shell and `~/.Xresources` by `xrdb`.

`zestlogin lock` and `zestlogin switch` do not work in X11 sessions, because X11 has no lock that programs cannot get around. Use the lock of the desktop there.

## Problems

Messages are in the journal: `journalctl -b -t zestlogin`, and those of the sessions: `journalctl -b -t zestlogin-session`. If the screen stays black, log in on a text console with Ctrl+Alt+F2.

## Security

- The password goes from the login screen to a process that runs as root and lives for one login. PAM checks it. It is not written to a file or to the journal.
- The compositor of the login screen accepts one program, which it starts itself. There is no socket for others.
- Only root and the user `zestlogin` can connect to the service. The login screen names a session from the session folders and cannot send a command.
- Every user can connect to `/run/zestlogin/control`. It lets the user whose session is shown and locked ask for another login screen. Only root can open a lock through it, which the login service does after PAM has accepted the user again. `loginctl unlock-session` does not open the lock.
- Pictures, themes and layouts of users are read by the login screen, not by root.
- `zestlogin configure` is the only part of the settings that runs as root. It takes no options, accepts only the settings listed under [Settings app](#settings-app) and checks each value. The login service has no D-Bus interface.
- GIFs and videos are decoded by `ffmpeg` in a sandbox of `bubblewrap`. It has no network and sees no files except those in `/usr` and the video.
- The lock screen checks the password in a separate process of your user, with the PAM file `zestlogin-lock`. This process accepts only the password of the user that runs it. The lock screen tells the compositor to unlock only after PAM has accepted.
- The processes that hold the password cannot be read by other programs of the same user and do not write core dumps. The memory of the root process is not swapped.
- Wrong passwords are counted by `pam_faillock`. With the settings of Arch Linux, three wrong passwords within 15 minutes lock the account for 10 minutes. This does not apply to root.

Not covered:

- The lock screen runs as your user, so its memory can be swapped. The one of the login service is not.
- A program that fills the screen can imitate the login screen. Before typing a password on a machine that others use, end such a program with Alt+SysRq+K, if SysRq is enabled.
- The compositor of the login screen sees all keys. A flaw in it, in libinput or in the graphics driver can expose the password.
- GNOME Keyring and the PAM module of KWallet keep a copy of the password in memory while they are in use.
- Anyone at the machine can change the arrangement of the monitors.
- The login screen can be swapped, and hibernation writes the memory to the disk. Encrypt the swap space.
- Anyone at the machine can restart it, shut it down and start another system. Only disk encryption protects the files from that.
- The code has not been reviewed by a third party.

## Limits

- The first login screen is on `tty1`, those for other users on `tty7` to `tty12`.
- Speech is not the interface of screen readers such as Orca, and does not support braille displays.
- Fingerprints are tested with a stand-in for the reader, not with a real one.
- After a lockout has ended, the first attempt can still be refused.
- The folders in `/var/lib/zestlogin/users` can be created by every user. A user can take the folder of another one, whose own background is then not shown. Files that belong to another user are not read.
- The lock screen does not unlock GNOME Keyring and KWallet when they were locked while the session was running.
- Monitors are arranged in rows. The monitors of the lowest row have their upper edges in line, those of the other rows their lower edges.
- Backgrounds are shown in SDR. Pictures can have up to 64 MB, GIFs and videos up to 512 MB.
- Without a graphics driver for Vulkan or OpenGL, only the first picture of a video is shown and there are no effects.
- The login screen is shown in SDR.
- Drawing tablets are not used.

## Build

Videos and effects come from `zestwall-engine`, a library in the repository of [zestshell](https://github.com/lemonxah/zestshell). Cargo downloads the commit named in `Cargo.toml`.

| Command | What it does |
| --- | --- |
| `just engine` | Take `zestwall-engine` from the newest commit of zestshell on GitHub |
| `just engine --local` | Take it from the folder `../zestshell`, to change both together. Such a version cannot be released |
| `just packages` | Build the archive, the Debian packages and the Fedora packages in containers with podman or docker: `target/packages` |
| `pkg/try.sh debian:13 fedora:latest` | Install the built packages on clean systems, check the passwords with PAM and remove them |
| `just release` | Run all tests, set the version, tag it and push it. GitHub then builds the packages and publishes the release. `--alpha`, `--beta`, `--dry-run` and a version such as `0.2.0` can be added |
| `just ppa` | Sign the released version and upload it to the Ubuntu PPA `ppa:lemonxah/tools`, where Launchpad builds it for Ubuntu 24.04 and 26.04. `--rev 2` uploads the same version again, `--no-upload` only builds and signs |
| `pkg/deb/test-source-build.sh ubuntu:24.04` | Try the build of the PPA on this computer |
| `just aur` | Push the released version to the AUR. `just release` does it for stable versions once the packages are there |

## Tests

```
just check
just test
just test-vm
just package
```

`cargo test --test film -- --ignored` plays videos and draws them. It needs ffmpeg, bubblewrap and a graphics card.

`just test-vm` needs QEMU and KVM. It logs in, restarts and breaks the login screen in virtual machines. The first run downloads an Arch Linux image. With `ZESTLOGIN_PACKAGE=<file>` it tests a package made by `just package`. With `ZESTTERM_PACKAGE=<file>` it logs in to that zestterm instead of a stand-in.

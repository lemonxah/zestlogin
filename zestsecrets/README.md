# zestsecrets

Keyring that is unlocked by logging in. Programs use it through `org.freedesktop.secrets`, the interface of libsecret that browsers, mail programs and `secret-tool` use, and through the secret portal for programs in a sandbox.

## Requirements

- systemd and a D-Bus session bus
- pinentry, for the password prompt
- For unlocking at login: a login service that uses `pam_zestsecrets.so`, such as [zestlogin](../README.md)
- For unlocking without a password: polkit and systemd 250 or newer

## Use

The package starts zestsecrets for every user who logs in. The first login with zestlogin after the installation creates the keyring with the login password.

To use it without a new login, or with another login service:

```
systemctl --user daemon-reload
systemctl --user start zestsecrets.socket zestsecrets.service
zestsecrets unlock
```

The first `unlock` creates the keyring and asks for a password. Choose the login password, so that logging in unlocks it.

| Command | Action |
| --- | --- |
| `zestsecrets status` | Show whether it is unlocked, whether programs use it, and problems |
| `zestsecrets unlock`, `lock` | Unlock or lock |
| `zestsecrets password` | Change the password |
| `zestsecrets list` | Show labels and attributes |
| `zestsecrets get site=mail` | Print the secret with these attributes |
| `zestsecrets set Mail site=mail` | Keep a secret, asked for or read from the input |
| `zestsecrets remove site=mail` | Remove it |
| `zestsecrets recovery new`, `use`, `remove` | [Recovery key](#recovery-key) |
| `zestsecrets passwordless on`, `off` | [Unlock without a password](#login-without-a-password) |
| `zestsecrets backups`, `restore <number>` | [Older copies](#copies-and-damaged-files) |
| `zestsecrets export`, `import` | [Move secrets](#export-and-import) |

It is locked when the session ends. If the same user has a session on two seats, it is locked when the first of them ends. When a program needs a secret while it is locked, pinentry asks for the password. Another program can be set with `ZESTSECRETS_PINENTRY` in the environment of the service.

### Turning it off

```
systemctl --user mask --now zestsecrets.service zestsecrets.socket
```

`systemctl --user unmask` with the same names turns it on again. For all users, use `sudo systemctl --global mask`.

### Another keyring on the same system

Only one program can provide `org.freedesktop.secrets`. If GNOME Keyring, KWallet or KeePassXC has it, zestsecrets waits until that one ends, and `zestsecrets status` shows `programs use: another keyring`. To use zestsecrets, turn the other one off or remove it, after [importing](#export-and-import) its secrets.

## Recovery key

`zestsecrets recovery new` asks for the password and shows a key of 36 letters and digits. It opens the keyring when the password is lost:

```
zestsecrets recovery use
```

This asks for the key and for a new password. The key stays valid after a password change. `recovery new` replaces it and `recovery remove` makes it useless. It is shown once and not kept. Whoever has the key and the file can read all secrets, so keep it outside of the computer.

## Copies and damaged files

Before the file is changed, a copy is kept in `~/.local/share/zestsecrets/backup` if the newest one is older than a day, and always before a password change. The newest five are kept. `zestsecrets backups` shows them, and `zestsecrets restore <number>` goes back to one. The state before that is kept as a copy too.

If the file is damaged, it is renamed to `damaged-<time>` in the same folder and the newest copy that is usable takes its place. `zestsecrets status` tells the name of the damaged file until it is deleted. If the file is intact but does not decrypt, it was changed by a program. It is then refused and stays where it is.

A copy opens with the password and the recovery key of its time. If the old password is known to somebody else, delete the `backup` folder after changing it.

## Export and import

| Command | Action |
| --- | --- |
| `zestsecrets export <file>` | Write all secrets to a file with a password of its own |
| `zestsecrets export --plain <file>` | Write them as JSON, without encryption |
| `zestsecrets import <file>` | Read either of these, or a `.keyring` file of GNOME Keyring |
| `zestsecrets import --gnome` | Read all keyrings in `~/.local/share/keyrings` |
| `zestsecrets import --running` | Copy from the keyring that programs use now, over D-Bus |

An export is readable by the user only and does not replace a file. An entry with the same collection and the same attributes is replaced if the imported one is newer. The other keyring is not changed.

`--gnome` asks for the password of each keyring, which is often the login password. `--running` is for KWallet, KeePassXC and other keyrings that provide `org.freedesktop.secrets`. zestsecrets has to be running too:

```
systemctl --user stop zestsecrets.service
```

Then start the other keyring, unlock it, and run:

```
systemctl --user start zestsecrets.service
zestsecrets unlock
zestsecrets import --running
```

The last command fails if zestsecrets itself provides the interface.

## Configuration

`~/.config/zestsecrets/config.toml`. Both settings are off by default.

```toml
lock-with-screen = false
lock-before-sleep = false
```

| Setting | Action when true |
| --- | --- |
| `lock-with-screen` | Lock when the screen is locked |
| `lock-before-sleep` | Lock before the computer sleeps |

`systemctl --user reload zestsecrets` reads the file again. zestshell-settings shows these settings and the actions of this page under "Keyring".

`lock-with-screen` follows the `LockedHint` of logind, so the lock screen has to set it. The lock screen of zestlogin does. While the screen is locked, a password prompt waits until it is unlocked.

### Unlocking with the lock screen

The PAM service of the lock screen needs this line after the lines that check the password:

```
-auth  optional  pam_zestsecrets.so
```

The lock screen has to call `pam_setcred` with `PAM_REINITIALIZE_CRED` or `PAM_REFRESH_CRED` after the check. The lock screen of zestlogin has the line and does this. With other lock screens, pinentry asks for the password when a program needs a secret. Unlocking the screen with a fingerprint does not unlock the keyring, because there is no password.

A lock screen can only open a keyring. It does not create one or change its password.

## Login without a password

With a fingerprint or an automatic login there is no password that could unlock the keyring. `zestsecrets passwordless on` makes a second key for these logins. It asks for the password of the keyring, and polkit asks for the login password.

The second key is encrypted by `systemd-creds` and kept in `/var/lib/zestsecrets`, readable by root only. The PAM module uses it at a login without a password. `zestsecrets passwordless off` deletes it.

What protects the secrets then:

| Computer | Somebody with the disk | Somebody with the running computer |
| --- | --- | --- |
| Without a TPM, disk not encrypted | Can read all secrets | Whoever can log in as the user |
| With a TPM, disk not encrypted | Needs this computer. Starting another system on it is enough | The same |
| Disk encrypted | Needs the key of the disk | The same |

Programs of the user cannot read or decrypt the second key. With an automatic login and no disk encryption, the keyring does not protect against somebody who has the computer. When the TPM is cleared or the system is moved to other hardware, the second key is lost. The password still works, and `passwordless on` makes a new key.

## Password changes

| Change | Result |
| --- | --- |
| Expired password, changed at the login of zestlogin | Changed here too |
| `passwd`, by root, or in a directory service | The next login does not unlock the keyring. The first prompt asks for the old password, and from then on the new one is used |
| `zestsecrets password` | The keyring has its own password and does not follow the login password. If both are the same again at a login, it follows again |

To change it together with `passwd`, add this line to the end of `/etc/pam.d/passwd`. It is optional:

```
-password  optional  pam_zestsecrets.so
```

The new login password is not kept for this. The PAM module, as root, gives the service a key that is made from it, and the service forgets that key when it ends.

## Secret portal

Programs in a sandbox, such as Flatpak programs, get a secret of their own from `org.freedesktop.portal.Secret` and encrypt their data with it. To let zestsecrets provide it, add this to `~/.config/xdg-desktop-portal/portals.conf`:

```
[preferred]
org.freedesktop.impl.portal.Secret=zestsecrets
```

Only the first file that is found is used, and this one comes before the file of the desktop. If the desktop has one in `/usr/share/xdg-desktop-portal`, copy its lines too. The secrets of GNOME Keyring for these programs are kept when they are imported.

## File

`~/.local/share/zestsecrets/secrets`, readable by the user only. All collections are in this file and share one password.

- The password is turned into a key with Argon2id (64 MiB, 3 passes, 1 lane). That key encrypts a random key, which encrypts the contents with XChaCha20-Poly1305.
- The recovery key and the key for logins without a password are X25519 keys. The file has their public halves, and the random key encrypted for each of them.
- Changing the password makes a new random key. Older copies of the file still open with the old password.
- Without the password, the file shows the number of entries, the names of the collections, a salted hash of each attribute, and which kinds of keys open it. Secrets, labels and dates are encrypted. A guess at an attribute, such as the name of a site, can be checked against its hash.
- The format is version 2. Version 1 is read and is replaced at the next change. zestsecrets 0.1.1 and older cannot read version 2.

## Security

- The login password is not sent to the service. The PAM module starts a process that turns the password into the key, and the service gets the key.
- The memory of the service cannot be read by other programs of the user, is not swapped and is not written to core dumps. Locking wipes the secrets from it.

Not covered:

- While it is unlocked, every program of the user can read every secret. There is no question per program. The interface does not have a dependable way to tell programs apart. This includes programs in a sandbox that may talk to `org.freedesktop.secrets`.
- A program of the user can show a false password prompt.
- An older copy of the file can be put back without being noticed.
- The strength of the file is the strength of the login password.
- The encryption between programs and the service uses the 1024-bit group that the interface prescribes. It hides secrets from a bus monitor and is not a protection against a determined attacker.
- root can read everything. Hibernation writes the memory to the disk.
- The code and the file format have not been reviewed by a third party.

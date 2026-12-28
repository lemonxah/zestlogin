# zestsecrets

Keyring that is unlocked by logging in. Programs use it through `org.freedesktop.secrets`, the interface of libsecret that browsers, mail programs and `secret-tool` use.

## Requirements

- systemd and a D-Bus session bus
- pinentry, for the password prompt
- For unlocking at login: a login service that uses `pam_zestsecrets.so`, such as [zestlogin](../README.md)

## Use

```
systemctl --user enable --now zestsecrets
zestsecrets unlock
```

The first `unlock` creates the keyring and asks for a password. Choose the login password, so that logging in unlocks it. If the keyring does not exist at the next login with zestlogin, it is created with the login password.

| Command | Action |
| --- | --- |
| `zestsecrets status` | Show whether it is unlocked, and whether programs use it |
| `zestsecrets unlock`, `lock` | Unlock or lock |
| `zestsecrets password` | Change the password |
| `zestsecrets list` | Show labels and attributes |
| `zestsecrets get site=mail` | Print the secret with these attributes |
| `zestsecrets set Mail site=mail` | Keep a secret, asked for or read from the input |
| `zestsecrets remove site=mail` | Remove it |

It is locked when the session ends. When a program needs a secret while it is locked, pinentry asks for the password. Another program can be set with `ZESTSECRETS_PINENTRY`.

If another keyring provides `org.freedesktop.secrets`, zestsecrets waits until that one ends. Secrets of other keyrings are not imported.

## Password changes

A password that has expired and is changed at the login of zestlogin is changed here too. For `passwd`, add this line to the end of `/etc/pam.d/passwd`:

```
-password  optional  pam_zestsecrets.so
```

Without it, or when root changes the password, run `zestsecrets password` afterwards.

## File

`~/.local/share/zestsecrets/secrets`, readable by the user only. All collections are in this file and share one password.

- The password is turned into a key with Argon2id (64 MiB, 3 passes, 1 lane). That key encrypts a random key, which encrypts the contents with XChaCha20-Poly1305. A changed file is refused.
- Changing the password makes a new random key. Older copies of the file still open with the old password.
- Without the password, the file shows the number of entries, the names of the collections, and a salted hash of each attribute. Secrets, labels and dates are encrypted. A guess at an attribute, such as the name of a site, can be checked against its hash.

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

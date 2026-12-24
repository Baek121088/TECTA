# Security

TECTA is a demo version. Please report a vulnerability privately: open
the **Security** tab of this repository and choose **Report a vulnerability**.

What to know when you use it:

- TECTA collects no data. Its only internet connection is to GitHub: at each
  start it asks this repository for a newer release, which tells GitHub your
  IP address and the version of TECTA. **TECTA** menu > **Check at every start**
  turns that off.
- An update is downloaded only when you choose **Update now**, over HTTPS from
  this repository's releases, and used only if its size and SHA-256 are those
  GitHub lists.
- **AI connection** is off by default. While it is on, TECTA listens on
  `127.0.0.1` only and asks for a random secret kept in
  `%LOCALAPPDATA%\TECTA\mcp.json`. Any program running under your Windows
  account can read that file and so drive TECTA.
- Python scripts run with your own Windows permissions. Run only scripts you
  trust. Opening a project never runs a script.
- Models read only files in their own folder. Projects do not open files on
  network computers you have not used in TECTA before.
- `tecta.exe` is not code-signed, so Windows SmartScreen may warn about it.
  Releases are built by GitHub from this repository:
  `gh attestation verify <file> --repo Baek121088/TECTA` checks a download.

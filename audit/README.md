# Historical audits

Preserved source, harnesses and output from independent audits of releases 0.1.0
to 0.3.2. They describe the machines and profiles used at the time and are not
current guidance.

The harnesses read a profile at `config/obtuse.toml`, which this repository no
longer ships. `tools/run-audits.sh` restores it from published history inside its
disposable clone. To repeat an audit exactly, check out the revision named in
its report.

The runner refuses to start on a host with a live Guardian broker, because some
cases submit a real shutdown request and expect it to be refused. Use a disposable
VM there. Some preserved cases record defects of old releases and fail by design.

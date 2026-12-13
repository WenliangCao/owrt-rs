// Only compiled in the disposable differential copy in replay.py.
// Replace the transport at the connection boundary, not the planner or
// execute/exec paths. No ubus socket exists in this lab.
struct Connection(Option<String>);

impl Connection {
    fn fault(step: &str) -> io::Result<()> {
        if fs::read_to_string("fault").as_deref().ok() == Some(step) {
            fs::remove_file("fault")?;
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        Ok(())
    }

    fn connect(path: Option<&str>) -> io::Result<Self> {
        assert!(path.is_none());
        Self::fault("connect")?;
        Ok(Self(None))
    }

    fn lookup_id_until(&mut self, path: &str, deadline: Instant) -> io::Result<u32> {
        assert!(deadline > Instant::now());
        Self::fault("lookup")?;
        self.0 = Some(path.to_owned());
        Ok(42)
    }

    fn invoke_status_until(
        &mut self,
        id: u32,
        method: &str,
        data: &[u8],
        deadline: Instant,
    ) -> io::Result<i32> {
        assert_eq!(id, 42);
        assert!(deadline > Instant::now());
        let mut f = OpenOptions::new().append(true).create(true).open("native")?;
        writeln!(f, "{} {method}", self.0.take().unwrap())?;
        f.write_all(&(data.len() as u32 + 4).to_be_bytes())?;
        f.write_all(data)?;
        Self::fault("lost-ack")?;
        Ok(if Self::fault("error-status").is_err() { 1 } else { 0 })
    }
}

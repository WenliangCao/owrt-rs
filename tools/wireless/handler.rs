// Diagnostic adapter compiled only into the disposable host checkout.
// Fixtures, identity and trace are the same ones used by the target replay.
pub(crate) fn run(args: &[String]) {
    if !args.is_empty() {
        let root = PathBuf::from(&args[0]);
        let input = json::parse(&args[1]).unwrap();
        let data = input.get("data").unwrap().clone();
        let config = generation(&input);
        let wire = json::parse(&args[2]).unwrap();
        let country = status_country(std::iter::once(args[3].as_str()));
        let mesh = args[4] == "true";
        let result = std::thread::spawn(move || {
            let schemas = Schemas::qualified(&root).unwrap();
            let phy = parse_wire(&wire);
            let setup = Setup::prepare(
                &config,
                schema::Fields::from_parameters(&config.device),
                country,
                &identity(),
                "phy0",
                &schemas,
            )
            .unwrap();
            let plan = setup.render(&phy, mesh, true).unwrap();
            let mut trace = Trace::default();
            let d = &setup.device;
            if d.reset_needed(&data) {
                runtime::reset(&mut trace, &d.target).unwrap();
            }
            let watches = runtime::apply(&mut trace, d, plan).unwrap();
            std::hint::black_box(watches);
            let files = Json::Object(
                trace
                    .files
                    .into_iter()
                    .map(|(key, value)| (key, Json::Str(value)))
                    .collect(),
            );
            let calls = Json::Array(
                trace
                    .calls
                    .into_iter()
                    .map(|(name, data)| {
                        Json::Array(vec![Json::Str(name), Json::Str("config_set".into()), data])
                    })
                    .collect(),
            );
            Json::Object(vec![("files".into(), files), ("calls".into(), calls)])
        })
        .join()
        .unwrap();
        println!("RESULT={}", result.to_compact());
    }
    let mem = Json::Array(
        ["/proc/self/status", "/proc/self/smaps_rollup"]
            .map(|path| Json::Str(std::fs::read_to_string(path).unwrap()))
            .into(),
    );
    println!("MEM={}", mem.to_compact());
}

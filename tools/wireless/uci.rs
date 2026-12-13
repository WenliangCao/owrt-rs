//! Compiled only against the pinned pre-rewrite source (see uci.py).
use owrt_netifd::wireless;

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().unwrap();
    let handlers = wireless::discover(std::path::Path::new(&path));
    assert_eq!(handlers.len(), 1);
    for folder in args {
        let radios = wireless::load_config(&folder, &handlers);
        match radios.as_slice() {
            [] => println!("null"),
            [radio] => println!("{}", wireless::handler_json(radio, &handlers, "{}")),
            _ => panic!("test topology contains only one radio"),
        }
    }
}

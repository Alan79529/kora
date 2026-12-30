fn main() {
    match kora_mcp::parse_cli(std::env::args().skip(1)) {
        Ok(kora_mcp::CliRequest::Help) => {
            eprintln!("{}", kora_mcp::HELP);
        }
        Ok(kora_mcp::CliRequest::Version) => {
            println!("kora-mcp {}", kora_mcp::SERVER_VERSION);
        }
        Ok(kora_mcp::CliRequest::SelfCheck { kora_home }) => {
            if let Err(err) = kora_mcp::print_self_check(kora_home.as_deref(), std::io::stdout()) {
                eprintln!("kora-mcp: {err:#}");
                std::process::exit(1);
            }
        }
        Ok(kora_mcp::CliRequest::Doctor {
            kora_home,
            json,
            self_check,
        }) => {
            if let Err(err) =
                kora_mcp::print_doctor(kora_home.as_deref(), json, self_check, std::io::stdout())
            {
                eprintln!("kora-mcp: {err:#}");
                std::process::exit(1);
            }
        }
        Ok(kora_mcp::CliRequest::Serve { kora_home }) => {
            if let Err(err) = kora_mcp::run_stdio(kora_home.as_deref()) {
                eprintln!("kora-mcp: {err:#}");
                std::process::exit(1);
            }
        }
        Err(err) => {
            eprintln!("kora-mcp: {err}");
            eprintln!("{}", kora_mcp::HELP);
            std::process::exit(2);
        }
    }
}

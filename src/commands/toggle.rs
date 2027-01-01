use crate::cli::ToggleArgs;
use crate::ipc::{self, Command};
use anyhow::{Result, bail};

pub fn run(args: &ToggleArgs) -> Result<()> {
    let command = if args.start {
        Command::Start
    } else if args.stop {
        Command::Stop
    } else if args.cancel {
        Command::Cancel
    } else if args.translate {
        Command::Translate
    } else {
        Command::Toggle
    };
    match ipc::request(&ipc::socket_path(), command)? {
        Some(reply) if reply.ok => {
            println!("{reply}");
            Ok(())
        }
        Some(reply) => bail!("{}", reply.error.unwrap_or_else(|| "refused".into())),
        None => {
            bail!("rwasr is not running; start `rwasr listen` or `rwasr service start`")
        }
    }
}

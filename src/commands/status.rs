use crate::ipc::{self, Command};
use crate::service::Service;
use anyhow::Result;
use serde_json::json;

pub fn run(json: bool) -> Result<()> {
    let daemon = ipc::request(&ipc::socket_path(), Command::Status);
    let service = Service::current().status()?;
    if json {
        let (daemon, error) = match daemon {
            Ok(reply) => (reply, None),
            Err(e) => (None, Some(format!("{e:#}"))),
        };
        let report = json!({
            "running": daemon.is_some(),
            "daemon": daemon,
            "error": error,
            "service": service,
        });
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    match daemon {
        Ok(Some(reply)) => println!("daemon:   {reply}"),
        Ok(None) => println!("daemon:   not running"),
        Err(e) => println!("daemon:   {e:#}"),
    }
    println!("service:  {service}");
    Ok(())
}

use crate::ipc::{self, Command};
use crate::service::Service;
use crate::theme::Theme;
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
    let theme = Theme::stdout();
    let daemon = match daemon {
        Ok(Some(reply)) => theme.focus(reply.to_string()),
        Ok(None) => theme.muted("not running".into()),
        Err(e) => theme.err(format!("{e:#}")),
    };
    println!("{}    {daemon}", theme.secondary("daemon:"));
    let state = service.to_string();
    let state = match service.job {
        Some(_) => theme.primary(state),
        None => theme.muted(state),
    };
    println!("{}   {state}", theme.secondary("service:"));
    Ok(())
}

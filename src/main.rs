// SPDX-License-Identifier: GPL-2.0-or-later
//! Publishes data of Aurora solar inverters to MQTT.

mod config;
mod discovery;
mod inverter;
mod mqtt;
mod poller;
mod protocol;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use clap::Parser;
use signal_hook::consts::{SIGINT, SIGTERM};

use crate::config::Config;
use crate::poller::{Poller, Ports};

/// Publish data of Power-One / ABB Aurora solar inverters to MQTT.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Configuration file
    #[arg(short, long, default_value = "/etc/aurora2mqtt/config.toml")]
    config: PathBuf,
    /// Validate the configuration and exit
    #[arg(long, conflicts_with = "once")]
    check: bool,
    /// Read every inverter once, print the values and exit (no MQTT, no writes)
    #[arg(long)]
    once: bool,
}

fn main() -> ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    match run(&Args::parse()) {
        Ok(code) => code,
        Err(e) => {
            log::error!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> Result<ExitCode> {
    let config = Config::load(&args.config)?;
    if args.check {
        println!("{}: OK", args.config.display());
        return Ok(ExitCode::SUCCESS);
    }
    if args.once {
        return Ok(read_once(&config));
    }

    let stop = Arc::new(AtomicBool::new(false));
    for signal in [SIGINT, SIGTERM] {
        signal_hook::flag::register(signal, Arc::clone(&stop)).context("cannot handle signals")?;
    }
    let publisher = mqtt::Publisher::connect(&config.mqtt)?;
    publisher.wait_connected(Duration::from_secs(5));
    let mut poller = Poller::new(&config, publisher);
    let stopped = || stop.load(Ordering::Relaxed);

    while !stopped() {
        for index in 0..config.inverters.len() {
            if stopped() {
                break;
            }
            poller.poll(index);
        }
        let next = Instant::now() + Duration::from_secs(config.poll.interval_secs);
        while !stopped() && Instant::now() < next {
            thread::sleep(Duration::from_millis(200));
        }
    }

    log::info!("shutting down");
    poller.shutdown();
    Ok(ExitCode::SUCCESS)
}

/// Fails if any inverter did not answer.
fn read_once(config: &Config) -> ExitCode {
    let mut ports = Ports::default();
    let mut code = ExitCode::SUCCESS;
    for inverter in &config.inverters {
        let address = inverter.address;
        let result = ports.with(config, inverter, |bus| {
            Ok(serde_json::json!({
                "state": bus.state(address)?,
                "info": bus.info(address)?,
                "dsp": bus.dsp(address)?,
                "energy": bus.energy(address)?,
            }))
        });
        match result {
            Ok(values) => println!("{}: {values:#}", inverter.name),
            Err(e) => {
                log::error!("{}: {e:#}", inverter.name);
                code = ExitCode::FAILURE;
            }
        }
    }
    code
}

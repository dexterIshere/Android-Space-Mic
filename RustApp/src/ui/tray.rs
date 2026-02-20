use std::sync::Arc;
use tokio::sync::mpsc;
use cosmic::iced::{futures::Stream, stream};
use ksni::blocking::TrayMethods;

use crate::fl;

#[derive(Debug, Clone)]
pub enum SystemTrayMsg {
    Show,
    Connect,
    Disconnect,
    Exit,
}

#[derive(Clone)]
pub struct SystemTrayStream {
    receiver: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<SystemTrayMsg>>>,
}

pub struct SystemTray {
    handle: ksni::blocking::Handle<AndroidMicTray>,
}

struct AndroidMicTray {
    sender: mpsc::UnboundedSender<SystemTrayMsg>,
    status: String,
    connected: bool,
}

impl ksni::Tray for AndroidMicTray {
    fn id(&self) -> String {
        "androidmic".to_string()
    }

    fn icon_name(&self) -> String {
        "audio-input-microphone".to_string()
    }

    fn title(&self) -> String {
        format!("AndroidMic - {}", self.status)
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            ksni::MenuItem::Standard(ksni::menu::StandardItem {
                label: fl!("tray_show_window"),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.sender.send(SystemTrayMsg::Show);
                }),
                ..Default::default()
            }),
            ksni::MenuItem::Separator,
            ksni::MenuItem::Standard(ksni::menu::StandardItem {
                label: fl!("tray_connect"),
                enabled: !self.connected,
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.sender.send(SystemTrayMsg::Connect);
                }),
                ..Default::default()
            }),
            ksni::MenuItem::Standard(ksni::menu::StandardItem {
                label: fl!("tray_disconnect"),
                enabled: self.connected,
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.sender.send(SystemTrayMsg::Disconnect);
                }),
                ..Default::default()
            }),
            ksni::MenuItem::Separator,
            ksni::MenuItem::Standard(ksni::menu::StandardItem {
                label: fl!("tray_exit"),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.sender.send(SystemTrayMsg::Exit);
                }),
                ..Default::default()
            }),
        ]
    }
}

impl SystemTray {
    pub fn new() -> anyhow::Result<(Self, SystemTrayStream)> {
        let (sender, receiver) = mpsc::unbounded_channel();

        let tray = AndroidMicTray {
            sender,
            status: fl!("state_disconnected"),
            connected: false,
        };

        let handle = tray.spawn()?;

        Ok((
            Self { handle },
            SystemTrayStream {
                receiver: Arc::new(tokio::sync::Mutex::new(receiver)),
            },
        ))
    }

    pub fn update_menu_state(&mut self, disconnected: bool, status: &str) {
        self.handle.update(|tray| {
            tray.status = status.to_string();
            tray.connected = !disconnected;
        });
    }
}

impl SystemTrayStream {
    pub fn sub(self) -> impl Stream<Item = SystemTrayMsg> {
        let receiver_arc = self.receiver.clone();

        stream::channel(1, |mut sender| async move {
            use cosmic::iced::futures::SinkExt;
            loop {
                let mut receiver = receiver_arc.lock().await;
                if let Some(msg) = receiver.recv().await {
                    if sender.send(msg).await.is_err() {
                        break;
                    }
                } else {
                    break;
                }
            }
        })
    }
}

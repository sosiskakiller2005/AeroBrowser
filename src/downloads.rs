use crate::dispatch;
use webview2_com::{Microsoft::Web::WebView2::Win32::*, StateChangedEventHandler};
use windows::core::Result;
pub struct Download {
    op: ICoreWebView2DownloadOperation,
    token: i64,
}
impl Download {
    pub fn watch(op: ICoreWebView2DownloadOperation, id: u64) -> Result<Self> {
        let mut token = 0;
        unsafe {
            op.add_StateChanged(
                &StateChangedEventHandler::create(Box::new(move |_, _| {
                    dispatch(move |app| {
                        if let Some(t) = app.find(id)
                            && let Some(v) = &mut t.view
                        {
                            v.downloads.retain(Self::active);
                            t.reset();
                        }
                        Ok(())
                    });
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(Self { op, token })
    }
    pub fn active(&self) -> bool {
        let mut state = COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS;
        unsafe {
            self.op.State(&mut state).is_err() || state == COREWEBVIEW2_DOWNLOAD_STATE_IN_PROGRESS
        }
    }
}
impl Drop for Download {
    fn drop(&mut self) {
        unsafe {
            let _ = self.op.remove_StateChanged(self.token);
        }
    }
}

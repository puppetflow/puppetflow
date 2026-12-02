use laravel::http::Redirect;

/// The flash messages that every page shows as a toast, as `flash.success` and `flash.error`.
pub trait FlashMessage: Sized {
    fn with_success(self, message: impl Into<String>) -> Self;

    fn with_error(self, message: impl Into<String>) -> Self;
}

impl FlashMessage for Redirect {
    fn with_success(self, message: impl Into<String>) -> Self {
        self.with("success", message.into())
    }

    fn with_error(self, message: impl Into<String>) -> Self {
        self.with("error", message.into())
    }
}

pub fn back_with_success(message: impl Into<String>) -> Redirect {
    Redirect::back().with_success(message)
}

pub fn back_with_error(message: impl Into<String>) -> Redirect {
    Redirect::back().with_error(message)
}

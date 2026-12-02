backed_enum! {
    pub enum MailboxWatcherRuleField {
        Body = "body",
        Subject = "subject",
        To = "to",
        From = "from",
        HasAttachments = "has_attachments",
        Size = "size",
    }
}

backed_enum! {
    pub enum MailboxWatcherRuleOperator {
        Contains = "contains",
        NotContains = "not_contains",
        Equals = "equals",
        GreaterThan = "greater_than",
        LessThan = "less_than",
        Regex = "regex",
    }
}

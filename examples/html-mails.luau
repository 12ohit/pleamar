-- Three invented mails, as HTML: the scene draws them, the logic only hands them over.
model.mails = {
    { body = "<body style='margin:0;padding:14px;font:15px sans-serif;color:#222'><b>Lantern Shop</b><br>Your order ships on Friday. <a href='https://example.invalid/track'>Track it</a>.</body>" },
    { body = "<body style='margin:0;padding:14px;font:15px sans-serif;color:#222'><table width='100%' style='border-collapse:collapse'><tr style='background:#1d3557;color:#fff'><th align='left' style='padding:6px'>Item</th><th align='right' style='padding:6px'>Amount</th></tr><tr><td style='padding:6px;border-bottom:1px solid #ccc'>Lanterns</td><td align='right' style='padding:6px;border-bottom:1px solid #ccc'>55.50</td></tr><tr><td style='padding:6px'>Hooks</td><td align='right' style='padding:6px'>14.00</td></tr></table></body>" },
    { body = "<body style='margin:0;padding:14px;font:15px sans-serif;color:#222'><p style='margin:0'>Thursday works. I will bring the samples.</p><blockquote style='margin:8px 0 0 0;padding-left:10px;border-left:3px solid #ccc;color:#666'>Are you free on Thursday afternoon?</blockquote></body>" },
}

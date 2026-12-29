Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class LightningQaMenuBounds
{
    [StructLayout(LayoutKind.Sequential)]
    public struct Point { public int X, Y; }

    [DllImport("user32", SetLastError = true)]
    private static extern bool ClientToScreen(IntPtr window, ref Point point);
    [DllImport("user32")] private static extern IntPtr GetForegroundWindow();
    [DllImport("user32")] private static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32")] private static extern IntPtr GetAncestor(IntPtr window, uint flags);
    [DllImport("user32")] private static extern bool GetCursorPos(out Point point);
    [DllImport("user32")] private static extern bool SetCursorPos(int x, int y);
    [DllImport("user32", SetLastError = true)]
    private static extern uint SendInput(uint count, Input[] inputs, int size);

    [StructLayout(LayoutKind.Sequential)]
    private struct MouseInput { public int X, Y; public uint Data, Flags, Time; public IntPtr Extra; }
    [StructLayout(LayoutKind.Sequential)]
    private struct Input { public uint Type; public MouseInput Mouse; }

    public static Point ClientOrigin(IntPtr window)
    {
        var point = new Point();
        if (!ClientToScreen(window, ref point))
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
        return point;
    }

    private static bool OverTestWindow(IntPtr window, Point point) =>
        GetForegroundWindow() == window && GetAncestor(WindowFromPoint(point), 2) == window;

    public static void ClickClientPoint(IntPtr window, int x, int y)
    {
        var origin = ClientOrigin(window);
        var target = new Point { X = origin.X + x, Y = origin.Y + y };
        if (!OverTestWindow(window, target) || !SetCursorPos(target.X, target.Y) ||
            !GetCursorPos(out Point current) || current.X != target.X || current.Y != target.Y ||
            !OverTestWindow(window, current))
            throw new InvalidOperationException("The click target is outside the foreground test window.");
        var inputs = new[] {
            new Input { Mouse = new MouseInput { Flags = 0x0002 } }, // left button down
            new Input { Mouse = new MouseInput { Flags = 0x0004 } }, // left button up
        };
        if (SendInput((uint)inputs.Length, inputs, Marshal.SizeOf<Input>()) != inputs.Length)
            throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
    }
}
'@

function MenuClientBounds($node) {
    $oldDpi = [LightningWindow]::SetThreadDpiAwarenessContext([IntPtr](-4))
    try {
        $rect = $node.Current.BoundingRectangle
        if ($rect.IsEmpty -or $rect.Width -le 0 -or $rect.Height -le 0) {
            throw "Missing visible bounds for $($node.Current.Name)"
        }
        $origin = [LightningQaMenuBounds]::ClientOrigin($script:handle)
        [Drawing.Rectangle]::FromLTRB(
            [Math]::Floor($rect.Left - $origin.X), [Math]::Floor($rect.Top - $origin.Y),
            [Math]::Ceiling($rect.Right - $origin.X), [Math]::Ceiling($rect.Bottom - $origin.Y))
    } finally {
        if ($oldDpi -ne [IntPtr]::Zero) { $null = [LightningWindow]::SetThreadDpiAwarenessContext($oldDpi) }
    }
}

function CompareMenuPage([string]$baseline, [string]$current, [Drawing.Rectangle]$page,
    [Drawing.Rectangle]$exclude = [Drawing.Rectangle]::Empty) {
    $script:stage = "Compare fixture content in $baseline and $current"
    $before = [Drawing.Bitmap]::new((Join-Path $resultDirectory "$baseline.png"))
    try {
        $after = [Drawing.Bitmap]::new((Join-Path $resultDirectory "$current.png"))
        try {
            if ($before.Size -ne $after.Size) { throw 'Browser client dimensions changed between screenshots' }
            $sample = [Drawing.Rectangle]::Intersect($page, [Drawing.Rectangle]::new(0, 0, $before.Width, $before.Height))
            # The fixture draws yellow row labels on a dark canvas. Sample those labels
            # as well as the rest of the page so a blank frame cannot pass on dark pixels alone.
            $pixels = $matched = $labels = $matchedLabels = 0
            for ($y = $sample.Top; $y -lt $sample.Bottom; $y += 3) {
                for ($x = $sample.Left; $x -lt $sample.Right; $x += 3) {
                    if ($exclude.Contains($x, $y)) { continue }
                    $old = $before.GetPixel($x, $y)
                    $new = $after.GetPixel($x, $y)
                    $same = [Math]::Abs([int]$old.R - $new.R) -le 8 -and
                        [Math]::Abs([int]$old.G - $new.G) -le 8 -and
                        [Math]::Abs([int]$old.B - $new.B) -le 8
                    $pixels++
                    if ($same) { $matched++ }
                    if ($old.R -ge 220 -and $old.G -ge 170 -and $old.G -le 220 -and $old.B -le 35) {
                        $labels++
                        if ($same) { $matchedLabels++ }
                    }
                }
            }
            $result.page_comparisons[$current] = [ordered]@{
                baseline = $baseline
                sampled_pixels = $pixels
                matching_pixels = $matched
                fixture_label_pixels = $labels
                matching_fixture_label_pixels = $matchedLabels
            }
            if ($pixels -lt 1000 -or $labels -lt 16) {
                throw "Baseline screenshot $baseline contains too little visible fixture content outside the popup"
            }
            if ($matched -lt 0.97 * $pixels -or $matchedLabels -lt 0.95 * $labels) {
                $message = "$current changed the fixture outside the popup ($matched/$pixels pixels, $matchedLabels/$labels fixture label pixels)"
                $script:menuFailures.Add($message)
                Write-Warning $message
            }
        } finally { $after.Dispose() }
    } finally { $before.Dispose() }
}

function ExpectMenuPage {
    Await 'the original fixture remains active' {
        if ((Address) -ceq ($baseUrl + '1')) { Find -name 'Lightning test 1' -kind Document }
    }
}

function CheckOutsideMenuClick([string]$theme, [string]$buttonId, [string]$popupId,
    [string]$baseline, [Drawing.Rectangle]$page) {
    $failuresBefore = $script:menuFailures.Count
    Act (Find -id $buttonId -kind Button)
    $popup = Await "the $popupId popup before an outside click" { Find -id $popupId }
    $bounds = MenuClientBounds $popup
    $bounds.Inflate(24, 24)
    $client = [LightningWindow]::Bounds($script:handle, $script:browser.Id)
    $visiblePage = [Drawing.Rectangle]::Intersect($page, [Drawing.Rectangle]::new(0, 0, $client.Right, $client.Bottom))
    if ($visiblePage.Width -lt 80 -or $visiblePage.Height -lt 80) { throw 'Fixture area is too small for an outside click' }
    $point = $null
    foreach ($fraction in @(0.8, 0.5, 0.2)) {
        foreach ($column in @(0.5, 0.2, 0.8)) {
            $x = $visiblePage.Left + [int]($visiblePage.Width * $column)
            $y = $visiblePage.Top + [int]($visiblePage.Height * $fraction)
            if (!$bounds.Contains($x, $y)) { $point = [Drawing.Point]::new($x, $y); break }
        }
        if ($null -ne $point) { break }
    }
    if ($null -eq $point) { throw "No visible fixture point outside the $popupId popup" }
    [LightningQaInput]::Focus($script:handle, $script:browser.Id)
    $null = Await 'the test browser is in the foreground before a pointer click' {
        [LightningQaInput]::IsForeground($script:handle)
    }
    $oldDpi = [LightningWindow]::SetThreadDpiAwarenessContext([IntPtr](-4))
    try { [LightningQaMenuBounds]::ClickClientPoint($script:handle, $point.X, $point.Y) }
    finally {
        if ($oldDpi -ne [IntPtr]::Zero) { $null = [LightningWindow]::SetThreadDpiAwarenessContext($oldDpi) }
    }
    $null = Await "the $popupId popup closes after clicking the fixture outside it" { !(Find -id $popupId) }
    $null = ExpectMenuPage
    $image = "$theme-$popupId-outside-click"
    Snapshot $image
    CompareMenuPage $baseline $image $page
    if ($script:menuFailures.Count -eq $failuresBefore) {
        Pass "Clicking the fixture dismisses $popupId in the $theme theme and preserves the page"
    }
}

function CheckMenuPair([string]$theme, [string]$engine) {
    $failuresBefore = $script:menuFailures.Count
    $document = ExpectMenuPage
    $page = MenuClientBounds $document
    $baseline = "$theme-00-fixture"
    Snapshot $baseline

    Act (Find -id menuButton -kind Button)
    $menu = Await 'the browser menu and its Settings command' {
        $candidate = Find -id menu
        if ($candidate -and (Find -name 'Настройки' -kind Button -within $candidate)) { $candidate }
    }
    $bounds = MenuClientBounds $menu
    $result.menu_bounds["$theme-browser"] = @{ width = $bounds.Width; height = $bounds.Height }
    # Allow for the popup's shadow beyond its accessibility bounds.
    $bounds.Inflate(24, 24)
    Snapshot "$theme-01-browser-menu-open"
    CompareMenuPage $baseline "$theme-01-browser-menu-open" $page $bounds
    [LightningQaInput]::Focus($script:handle, $script:browser.Id)
    $null = Await 'the test browser is in the foreground before Escape' {
        [LightningQaInput]::IsForeground($script:handle)
    }
    [System.Windows.Forms.SendKeys]::SendWait('{ESC}')
    $null = Await 'the browser menu closes after Escape' { !(Find -id menu) }
    $null = ExpectMenuPage
    Snapshot "$theme-02-browser-menu-closed"
    CompareMenuPage $baseline "$theme-02-browser-menu-closed" $page

    Act (Find -id addressEngine -kind Button)
    $option = Await "$engine in the address search engine menu" {
        $list = Find -id engines
        if ($list) { Find -name $engine -kind Button -within $list }
    }
    $bounds = MenuClientBounds (Find -id engines)
    $result.menu_bounds["$theme-search"] = @{ width = $bounds.Width; height = $bounds.Height }
    $bounds.Inflate(24, 24)
    Snapshot "$theme-03-search-menu-open"
    if ($MenuOutsideClick) {
        $item = MenuClientBounds $option
        [LightningQaMenuBounds]::ClickClientPoint($script:handle, ($item.Left + $item.Width / 2), ($item.Top + $item.Height / 2))
    } else {
        Act $option
    }
    $null = Await "the search engine menu closes and $engine is selected" {
        !(Find -id engines) -and (Find -id addressEngine -name "Поисковая система — $engine" -kind Button)
    }
    $null = ExpectMenuPage
    Snapshot "$theme-04-search-menu-closed"
    CompareMenuPage $baseline "$theme-03-search-menu-open" $page $bounds
    CompareMenuPage $baseline "$theme-04-search-menu-closed" $page
    if ($script:menuFailures.Count -eq $failuresBefore) {
        Pass "Both menus preserve the fixture while open and after closing in the $theme theme"
    }
    if ($MenuOutsideClick) {
        CheckOutsideMenuClick $theme 'menuButton' 'menu' $baseline $page
        CheckOutsideMenuClick $theme 'addressEngine' 'engines' $baseline $page
    }
}

function CheckMenus {
    $script:menuFailures = [Collections.Generic.List[string]]::new()
    $result.page_comparisons = [ordered]@{}
    $result.menu_bounds = [ordered]@{}
    OpenBrowser -First
    Visit 1 1
    CheckMenuPair 'dark' 'Google'

    OpenSettingsTab
    Act (Await 'the Appearance settings section' { Find -name 'Оформление' -kind Button })
    Act (Await 'the light theme control' { Find -name 'Светлая' -kind Button })
    $null = Await 'the light theme is selected' {
        $button = Find -name 'Светлая' -kind Button
        $pattern = $null
        $button -and $button.TryGetCurrentPattern($toggle, [ref]$pattern) -and $pattern.Current.ToggleState -eq 'On'
    }
    CloseSettingsTab
    CheckMenuPair 'light' 'DuckDuckGo'
    foreach ($kind in @('browser', 'search')) {
        $dark = $result.menu_bounds["dark-$kind"]
        $light = $result.menu_bounds["light-$kind"]
        if ([Math]::Abs($dark.width - $light.width) -gt 2 -or [Math]::Abs($dark.height - $light.height) -gt 2) {
            $script:menuFailures.Add("The $kind menu dimensions changed between themes")
        }
    }

    # Finish the regression checks on older builds that still lack the Home button.
    $homeButton = Find -id homeButton -name 'Домой' -kind Button
    if (!$homeButton) {
        $script:menuFailures.Add('Missing Home button with automation ID homeButton and accessible name Домой')
    } else {
        Act $homeButton
        $null = Await 'Home opens a new active start tab and keeps the original fixture tab' {
            (Address) -ceq '' -and (Find -id query -kind Edit) -and (FindTab 1) -and
                (Find -name 'Закрыть вкладку «Новая вкладка»' -kind Button)
        }
        Snapshot 'light-05-home-new-tab'
        Act (FindTab 1)
        $document = ExpectMenuPage
        Snapshot 'light-06-return-to-fixture'
        $failuresBefore = $script:menuFailures.Count
        CompareMenuPage 'light-00-fixture' 'light-06-return-to-fixture' (MenuClientBounds $document)
        if ($script:menuFailures.Count -eq $failuresBefore) {
            Pass 'Home opens a new tab and the original fixture still renders when switched back to it'
        }
    }

    if ($script:menuFailures.Count) {
        $script:stage = 'Menu acceptance'
        throw ($script:menuFailures -join '. ')
    }
    CloseBrowser
}

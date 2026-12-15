// The FOV restriction panel of the Advanced settings window (its "Field of view" section, docs/UI_SPEC.md): the tick, the list of the user's profiles (UserFovStore), the render quality,
// the stream fit and the pipeline preview. Every change that needs a streamer restart closes the streamer (never starts it again) and the tick row says so while it runs.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Windows.Forms;

namespace AirFrameXR
{
    public class FovRestrictionPanel : FlowLayoutPanel
    {
        const int WrapWidth = 600;
        const string V = "video.";
        const string Restart = "needs streamer restart"; static string RestartSentence => L.FovPanel_NeedsStreamerRestart;
        readonly string storePath;
        readonly ToolTip tips = new ToolTip { AutoPopDelay = 20000, InitialDelay = 300 };
        readonly Label status = Ui.Line("");
        readonly Timer warnTimer = new Timer { Interval = 2000 };
        readonly List<UserFov> profiles = new List<UserFov>();
        CheckBox fovTick = new CheckBox();   // the state behind the two radio buttons (never shown): ticked = the restriction
        RadioButton stockRb, restrictRb; ComboBox profileBox; Label fovNote, fovShare, clientHint, closeWarn;
        Button manage;
        CheckBox spendTick, aboveTick; NumericUpDown spendBox; Label spendInfo, spendRange;   // "Spend the savings on quality": a percentage, committed once (Enter, leaving the box, or 0.8 s after the last change)
        readonly Timer commitTimer = new Timer { Interval = 800 };
        CheckBox fitTick; Label fitNote, pipeLine, pipeBand; FlowLayoutPanel pipeWarn;
        FlowLayoutPanel densityBox; RadioButton performanceRb, balancedRb, sharpRb; Label densityLine, sliderLine; CheckBox sharpenTick;   // the picture presets (1.4, docs/FOV_CONTRACT_PLAN.md, Vision Pro)
        readonly List<Control> legacyRows = new List<Control>();   // 1.3's render percentage, supersampling, stream fit and pipeline fold: hidden where the presets apply
        string testDensity = "balanced";   // the UI harness: the mode shown (nothing is written)
        bool densityOn;   // the section applies (a Vision Pro, or the harness): Visible reads false while the window is not shown yet
        int[] streamEye;   // the stream's per-eye size (session.json, the user's resolution settings); null = not known yet
        double[] clientFov;   // the headset's tangents per edge (outer, inner, upper, lower), averaged over the two eyes; null = no headset seen yet
        readonly double[] testClient; readonly bool testTick; readonly int[] testEye; readonly bool testFit;   // the UI harness: a pretend headset, the restriction ticked, a stream size, the fit on
        bool loading, syncing;


        public FovRestrictionPanel(double[] clientFovForTest = null, bool tickForTest = false, int[] streamEyeForTest = null, bool fitForTest = false, string storePathForTest = null)
        {
            testClient = clientFovForTest; testTick = tickForTest; testEye = streamEyeForTest; testFit = fitForTest; storePath = storePathForTest;
            FlowDirection = FlowDirection.TopDown; WrapContents = false; AutoSize = true; AutoSizeMode = AutoSizeMode.GrowAndShrink; Margin = new Padding(0);
            clientFov = testClient ?? HeadsetBox();

            // the choice: the vendor's own view (Apple, Meta: what the headset declares) or a restriction, a rectangle the game is told (the same for every headset)
            stockRb = new RadioButton { AutoSize = true, Text = L.FovPanel_StockVendorView, AccessibleName = L.FovPanel_StockVendorViewName, Margin = new Padding(3, 4, 3, 0) };
            restrictRb = new RadioButton { AutoSize = true, Text = L.FovPanel_FovRestriction, AccessibleName = L.FovPanel_FovRestrictionName, Margin = new Padding(3, 8, 6, 0) };
            profileBox = new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList, Width = 300, FormattingEnabled = true, AccessibleName = L.FovPanel_FovProfileName, Margin = new Padding(3, 5, 8, 0) };
            profileBox.Format += (s, e) => { if (e.ListItem is UserFov u) e.Value = u.Name + "   " + string.Join(" / ", u.Tan.Select(v => v.ToString("0.00", CultureInfo.InvariantCulture))); };
            closeWarn = new Label { Text = L.FovPanel_StreamerWillBeClosed, AutoSize = true, ForeColor = Color.Firebrick, Font = Ui.Bold, Margin = new Padding(4, 7, 3, 0), Visible = false };   // 2.0: the window's notice bar offers the restart instead
            Ui.Exclusive(stockRb, restrictRb);   // the second sits in a row panel of its own: Windows Forms would not make them one group
            stockRb.CheckedChanged += (s, e) => { if (!syncing && stockRb.Checked) { syncing = true; fovTick.Checked = false; syncing = false; } };
            restrictRb.CheckedChanged += (s, e) => { if (!syncing && restrictRb.Checked) { syncing = true; fovTick.Checked = true; syncing = false; } };
            fovTick.CheckedChanged += (s, e) => { if (!syncing) { syncing = true; restrictRb.Checked = fovTick.Checked; stockRb.Checked = !fovTick.Checked; syncing = false; } };
            var top = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = new Padding(0) };
            top.Controls.Add(restrictRb); top.Controls.Add(profileBox); top.Controls.Add(closeWarn);
            Controls.Add(stockRb); Controls.Add(top);
            stockRb.Checked = true;
            tips.SetToolTip(stockRb, L.FovPanel_StockTip);
            tips.SetToolTip(restrictRb, FovTip); tips.SetToolTip(profileBox, L.FovPanel_ProfileListTip);

            fovNote = Ui.Line(""); fovNote.ForeColor = Color.DimGray; fovNote.Margin = new Padding(22, 2, 3, 0); fovNote.MaximumSize = new Size(WrapWidth, 0);
            fovShare = Ui.Line(""); fovShare.ForeColor = Color.SeaGreen; fovShare.Margin = new Padding(22, 0, 3, 2); fovShare.MaximumSize = new Size(WrapWidth, 0);
            clientHint = Ui.Line(""); clientHint.ForeColor = Color.DimGray; clientHint.Margin = new Padding(22, 0, 3, 2); clientHint.MaximumSize = new Size(WrapWidth, 0);
            Controls.Add(fovNote); Controls.Add(fovShare); Controls.Add(clientHint);

            // what the restriction saves, and how much of it to spend on the game's render quality: no slider (it committed on every move), one percentage box
            spendInfo = Ui.Line(""); spendInfo.ForeColor = Color.SeaGreen; spendInfo.Margin = new Padding(22, 0, 3, 2); spendInfo.MaximumSize = new Size(WrapWidth, 0);
            var spendRow = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = new Padding(22, 2, 0, 0) };
            legacyRows.Add(spendRow);
            spendTick = new CheckBox { AutoSize = true, Text = L.FovPanel_SpendSavings, AccessibleName = L.FovPanel_SpendSavingsName, Margin = new Padding(0, 4, 6, 0) };
            spendBox = new NumericUpDown { Minimum = 50, Maximum = 100, Increment = 5, Value = 100, Width = 62, AccessibleName = L.FovPanel_SharePixelName, Enabled = false };
            aboveTick = new CheckBox { AutoSize = true, Text = L.FovPanel_AllowAbove100, AccessibleName = L.FovPanel_AllowAbove100Name, Margin = new Padding(22 + 20, 0, 0, 0), Enabled = false };
            spendRow.Controls.Add(spendTick); spendRow.Controls.Add(spendBox); spendRow.Controls.Add(new Label { Text = L.FovPanel_PctOfPixelForPixel, AutoSize = true, Margin = new Padding(3, 6, 0, 0) });   // the supersampling tick has a line of its own: beside the box the row was wider than the panel
            spendRange = Ui.Line(""); spendRange.ForeColor = Color.DimGray; spendRange.Margin = new Padding(22, 0, 3, 2); spendRange.MaximumSize = new Size(WrapWidth, 0);
            Controls.Add(spendInfo); Controls.Add(spendRow); Controls.Add(aboveTick); Controls.Add(spendRange);

            // stream sharpness (docs/FOV_CONTRACT_PLAN.md phase 0, Vision Pro): how the stream is sized, and what reaches the eye at the centre. The three buttons share one container,
            // so Windows Forms makes them one group.
            densityBox = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Margin = new Padding(0, 6, 0, 0) };
            var dTitle = Ui.Line(L.FovPanel_PictureVisionPro, Ui.Bold); dTitle.Margin = new Padding(3, 2, 3, 0);
            performanceRb = new RadioButton { AutoSize = true, Text = L.FovPanel_PerformanceChoice, AccessibleName = L.FovPanel_PerformanceName, Margin = new Padding(22, 2, 3, 0) };
            balancedRb = new RadioButton { AutoSize = true, Text = L.FovPanel_BalancedChoice, AccessibleName = L.FovPanel_BalancedName, Margin = new Padding(22, 0, 3, 0) };
            sharpRb = new RadioButton { AutoSize = true, Text = L.FovPanel_SharpChoice, AccessibleName = L.FovPanel_SharpName, Margin = new Padding(22, 0, 3, 0) };
            densityLine = Ui.Line(""); densityLine.ForeColor = Color.DimGray; densityLine.Margin = new Padding(40, 2, 3, 0); densityLine.MaximumSize = new Size(WrapWidth - 18, 0);
            sliderLine = Ui.Line(""); sliderLine.ForeColor = Color.SeaGreen; sliderLine.Margin = new Padding(40, 2, 3, 2); sliderLine.MaximumSize = new Size(WrapWidth - 18, 0);
            sharpenTick = new CheckBox { AutoSize = true, Text = L.FovPanel_SharpenInHeadset, AccessibleName = L.FovPanel_SharpenInHeadsetName, Margin = new Padding(22, 6, 3, 0) };
            tips.SetToolTip(sharpenTick, L.FovPanel_SharpenTip);
            sharpenTick.CheckedChanged += (s, e) => { if (!loading) SharpenChanged(); };
            densityBox.Controls.Add(dTitle); densityBox.Controls.Add(performanceRb); densityBox.Controls.Add(balancedRb); densityBox.Controls.Add(sharpRb); densityBox.Controls.Add(densityLine); densityBox.Controls.Add(sliderLine); densityBox.Controls.Add(sharpenTick);
            Controls.Add(densityBox);
            foreach (var rb in new[] { performanceRb, balancedRb, sharpRb }) { tips.SetToolTip(rb, DensityTip); var r0 = rb; r0.CheckedChanged += (s, e) => { if (!loading && r0.Checked) DensityChanged(r0 == performanceRb ? "performance" : r0 == sharpRb ? "sharp" : "balanced"); }; }
            tips.SetToolTip(spendTick, SpendTip); tips.SetToolTip(spendBox, SpendTip); tips.SetToolTip(aboveTick, L.FovPanel_AboveTip);
            spendTick.CheckedChanged += (s, e) => { spendBox.Enabled = aboveTick.Enabled = spendTick.Checked; if (!loading) ScheduleCommit(true); };
            spendBox.ValueChanged += (s, e) => { if (!loading && spendTick.Checked) ScheduleCommit(false); };
            spendBox.KeyDown += (s, e) => { if (e.KeyCode == Keys.Enter) { e.SuppressKeyPress = true; CommitSpend(); } };
            spendBox.Leave += (s, e) => { if (commitTimer.Enabled) CommitSpend(); };
            aboveTick.CheckedChanged += (s, e) => { if (!loading) { RefreshSpend(); ScheduleCommit(true); } };
            commitTimer.Tick += (s, e) => CommitSpend();

            var row = new FlowLayoutPanel { AutoSize = true, WrapContents = false, Margin = new Padding(0, 2, 0, 0) };
            manage = new Button { Text = L.FovPanel_ManageProfiles, AutoSize = true, AccessibleName = L.FovPanel_ManageProfilesName, Margin = new Padding(22, 2, 8, 2) };
            manage.Click += (s, e) => StartManager();
            tips.SetToolTip(manage, L.FovPanel_ManageTip);
            row.Controls.Add(manage);
            status.ForeColor = Color.SeaGreen; status.Margin = new Padding(3, 8, 3, 0); status.MaximumSize = new Size(WrapWidth, 0);
            row.Controls.Add(status);
            Controls.Add(row);

            // the render quality, the stream fit and the pipeline preview: behind a fold, so the card stays the size it was
            var more = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Margin = new Padding(0) };
            fitTick = new CheckBox { AutoSize = true, Text = L.FovPanel_FitStream, AccessibleName = L.FovPanel_FitStreamName };
            tips.SetToolTip(fitTick, FitTip);
            more.Controls.Add(fitTick);
            fitNote = Ui.Line(""); fitNote.ForeColor = Color.DimGray; fitNote.Margin = new Padding(22, 0, 3, 2); fitNote.MaximumSize = new Size(WrapWidth, 0);
            more.Controls.Add(fitNote);
            var pipeTitle = Ui.Line(L.FovPanel_PipelineTitle, Ui.Bold); pipeTitle.Margin = new Padding(3, 10, 3, 0);
            more.Controls.Add(pipeTitle);
            pipeLine = Ui.Line(""); pipeLine.ForeColor = Color.DimGray; pipeLine.Margin = new Padding(22, 2, 3, 0); pipeLine.MaximumSize = new Size(WrapWidth, 0);
            pipeBand = Ui.Line(""); pipeBand.ForeColor = Color.DimGray; pipeBand.Margin = new Padding(22, 0, 3, 0); pipeBand.MaximumSize = new Size(WrapWidth, 0);
            pipeWarn = new FlowLayoutPanel { FlowDirection = FlowDirection.TopDown, WrapContents = false, AutoSize = true, Margin = new Padding(22, 0, 3, 2) };
            more.Controls.Add(pipeLine); more.Controls.Add(pipeBand); more.Controls.Add(pipeWarn);
            var fold = Ui.Expander(L.FovPanel_StreamFitFold, more, testFit || testEye != null);
            Controls.Add(fold); legacyRows.Add(fold);

            fovTick.CheckedChanged += (s, e) => FovTickChanged();
            profileBox.SelectedIndexChanged += (s, e) => ProfileChanged();
            fitTick.CheckedChanged += (s, e) => FitChanged();
            HandleCreated += (s, e) => { var f = FindForm(); if (f != null) f.Activated += (s2, e2) => { if (!loading) Reload(); }; };   // a tool (the wizard, the manager) may have changed the settings while this window was behind
            Disposed += (s, e) => { warnTimer.Dispose(); commitTimer.Dispose(); tips.Dispose(); };
            Reload();
        }

        /// the headset's own box: for a Vision Pro its whole frustum at sliders 1 (1.4: the box saved at the last connection is the one the streamer sent, a profile
        /// wider than it must stay choosable), for another headset the box it declared at its last connection
        static double[] HeadsetBox() => new AppSettings().Kind == HeadsetKind.VisionPro ? (double[])PipelineModel.StreamDensity.AvpBoxAtFov1.Clone() : AppSettings.ReadClientFov();

        void StartManager()
        {
            // a dialog of the window (2.0; configure.exe --fov until then)
            try { using (var f = new FovManagerForm()) f.ShowDialog(FindForm()); Reload(); }
            catch (Exception e) { status.Text = L.FovPanel_CouldNotOpenManager + e.Message; status.ForeColor = Color.Firebrick; }
        }

        // ---- state <-> settings ------------------------------------------------------------------------------------------------------------------------------

        public UserFov Selected => profileBox.SelectedItem as UserFov;
        public bool Restricted => fovTick.Checked;
        public bool TickEnabled => fovTick.Enabled;
        public int ProfileCount => profiles.Count;
        public string Note => fovNote.Text;
        /// the UI harness: the savings tick and its percentage as they would look once chosen (nothing is written)
        public void SpendForTest(double pct, bool above)
        {
            loading = true;
            spendTick.Checked = pct > 0; aboveTick.Checked = above;
            spendBox.Value = Math.Max(spendBox.Minimum, Math.Min(spendBox.Maximum, (decimal)(pct > 0 ? pct : 100)));
            loading = false;
            RefreshSpend();
            if (pct > 0) { loading = true; spendBox.Value = Math.Max(spendBox.Minimum, Math.Min(spendBox.Maximum, (decimal)pct)); loading = false; RefreshSpend(); }
        }

        /// the UI harness: choose a profile as a click would (ticking the restriction when it is off)
        public void SelectForTest(string id, bool tick) { var u = profiles.FirstOrDefault(p => p.Id == id); if (u != null) { profileBox.SelectedItem = u; if (tick) fovTick.Checked = true; } }

        /// Reads the files again (the manager may have changed the list; the headset may have connected since).
        public void Reload()
        {
            loading = true;
            var st = new AppSettings();
            clientFov = testClient ?? HeadsetBox();
            if (storePath == null)
            {
                UserFovStore.SeedFromShipped(st.HeadsetName);
                UserFovStore.KeepCurrentValues(st);
            }
            profiles.Clear();
            foreach (var u in UserFovStore.Load(storePath)) if (clientFov == null || FovValidator.Check(u.Tan, FovUnit.Tangent, clientFov).Usable) profiles.Add(u);
            var want = Json.Str(st.Root, V + "fov_profile", "");
            var cur = new[] { st.FovOuter, st.FovInner, st.FovUpper, st.FovLower };
            var pick = profiles.FirstOrDefault(u => u.Id == want)
                ?? (st.FovOverride ? profiles.FirstOrDefault(u => Enumerable.Range(0, 4).All(k => Math.Abs(u.Tan[k] - cur[k]) < 0.006)) : null)
                ?? profiles.FirstOrDefault();
            profileBox.Items.Clear(); foreach (var u in profiles) profileBox.Items.Add(u);
            if (pick != null) profileBox.SelectedItem = pick;
            bool other = st.FovOverride && clientFov != null && !st.FovFits(clientFov);   // saved for a headset with another field of view (absolute tangents would cut this one)
            bool on = testTick || (st.FovOverride && !other);
            streamEye = testEye ?? ReadStreamEye();
            spendTick.Checked = st.RenderSpendPct > 0;
            spendBox.Value = Math.Max(spendBox.Minimum, Math.Min(spendBox.Maximum, (decimal)(st.RenderSpendPct > 0 ? st.RenderSpendPct : 100)));
            aboveTick.Checked = st.RenderAboveStream;
            spendBox.Enabled = aboveTick.Enabled = spendTick.Checked;
            fitTick.Enabled = clientFov != null;
            fitTick.Checked = clientFov != null && (testFit || st.StreamFitWindow);
            fovTick.Enabled = profiles.Count > 0;   // a profile can be chosen before any headset was seen (the cap at the headset's box is applied when it is known)
            profileBox.Enabled = profiles.Count > 0;
            fovTick.Checked = on && fovTick.Enabled;
            restrictRb.Enabled = fovTick.Enabled; stockRb.Enabled = true;
            var dm = testClient != null ? testDensity : PipelineModel.StreamDensity.Mode(st);
            performanceRb.Checked = dm == "performance"; balancedRb.Checked = dm == "balanced"; sharpRb.Checked = dm == "sharp";   // "bitrate" (1.3, set by hand): none
            sharpenTick.Checked = Json.Bool(st.Root, "video.client_sharpen", true);
            densityOn = testClient != null || st.Kind == HeadsetKind.VisionPro;
            densityBox.Visible = densityOn;
            foreach (var c in legacyRows) c.Visible = !densityOn;
            aboveTick.Visible = !densityOn;
            loading = false;
            FovLabels();
        }

        /// the tangents the game is told: the chosen profile's, never above the headset's own
        double[] FovValues()
        {
            var t = Selected?.Tan ?? clientFov;
            return Enumerable.Range(0, 4).Select(k => clientFov != null ? Math.Min(t[k], clientFov[k]) : t[k]).ToArray();
        }

        void FovLabels()
        {
            FovLabelsText();
            UpdateDensity();
            if (densityOn) { clientHint.Text = ""; fovShare.Text = ""; }   // the presets: the readout and the slider advice below replace the share and the FoV Scale hint
            fovShare.Visible = fovShare.Text.Length > 0; clientHint.Visible = clientHint.Text.Length > 0;   // an empty line would leave a gap in the card
            densityLine.Visible = densityLine.Text.Length > 0; sliderLine.Visible = sliderLine.Text.Length > 0;
        }

        /// the UI harness: the stream sharpness shown as if chosen (nothing is written)
        public void DensityForTest(string mode)
        {
            testDensity = mode;
            loading = true; performanceRb.Checked = mode == "performance"; balancedRb.Checked = mode == "balanced"; sharpRb.Checked = mode == "sharp"; loading = false;
            FovLabels();
        }

        string DensityMode => performanceRb.Checked ? "performance" : balancedRb.Checked ? "balanced" : sharpRb.Checked ? "sharp" : "bitrate";

        /// live: the streamer window forwards it to the host (client_sharpen on|off), which tells the headset app; no restart
        void SharpenChanged()
        {
            if (testClient != null) return;
            var st = new AppSettings();
            if (sharpenTick.Checked) Json.Remove(st.Root, "video.client_sharpen"); else Json.Set(st.Root, "video.client_sharpen", false);   // on is the default
            try { st.Save(); } catch (Exception e) { status.Text = L.FovPanel_CannotWriteSettings + e.Message; status.ForeColor = Color.Firebrick; return; }
            Log.Write("INFO", "fov: headset sharpening " + (sharpenTick.Checked ? "on" : "off") + " (live)");
            status.Text = L.FovPanel_Saved + (StreamerProc.Running ? L.FovPanel_AppliedToHeadsetNow : L.FovPanel_TakenAtNextStart); status.ForeColor = Color.SeaGreen;
        }

        void DensityChanged(string mode)
        {
            if (testClient != null) { testDensity = mode; FovLabels(); return; }
            var st = new AppSettings();
            if (mode == "balanced") Json.Remove(st.Root, PipelineModel.StreamDensity.Key); else Json.Set(st.Root, PipelineModel.StreamDensity.Key, mode);   // a switch at its default is removed
            Save(st, "picture " + mode, Restart);
            FovLabels();
        }

        /// What the next streamer start gives at the centre of the view: the compile's own numbers (SessionCompiler.Preview), or for the UI harness the same sizing on its pretend box
        void UpdateDensity()
        {
            if (densityLine == null) return;
            densityLine.Text = sliderLine.Text = "";
            if (!densityOn) return;
            var c = CultureInfo.InvariantCulture;
            PipelineModel.RateMap rm = null; PipelineModel.StreamDensity.Result d = null;
            try
            {
                rm = PipelineModel.RateMapFoveation.Load(PipelineModel.PictureEdgesFoveation.ProfilePath);
                if (testClient != null) d = rm == null ? null : PipelineModel.PictureEdgesFoveation.PreviewFor(DensityMode, testEye ?? rm.RecommendedEye, testClient, fovTick.Checked ? FovValues() : null, rm, 275, 100);
                else { SessionCompiler.Preview(new AppSettings(), AppSettings.ReadClientFov()); d = PipelineModel.PictureEdgesFoveation.Last; }
            }
            catch (Exception e) { densityLine.Text = L.FovPanel_NotComputed + e.Message; return; }
            if (rm == null) { densityLine.Text = L.FovPanel_ProfileMissing; return; }
            if (d == null) { densityLine.Text = L.FovPanel_StreamSizeNotKnown; return; }
            string Z(int[] z) => z[0] + " \u00D7 " + z[1];
            string P(double[] p) => p[0].ToString("0", c) + " \u00D7 " + p[1].ToString("0", c);
            densityLine.Text = string.Format(L.FovPanel_NextStartDensity, Z(d.Eye), P(d.StreamPpd), (fovTick.Checked && d.Window != null ? string.Format(L.FovPanel_TheGameDensity, Z(d.Game), P(d.GamePpd)) : ""), d.HeadsetPpd.ToString("0", c), Z(d.Encoded), d.Mpx.ToString("0.0", c), d.Bpp.ToString("0.00", c), d.Mbps.ToString("0", c), d.Fps.ToString("0", c))
                + (testClient == null && AppSettings.ReadClientFov() == null ? L.FovPanel_BoxNotSavedYet : "");
            bool thin = d.Bpp > 0 && d.Bpp < 0.15, big = d.Mpx > 22.7, oneEngine = PipelineModel.ReadEngines() == 1 && d.Mpx > 8;
            if (thin) densityLine.Text += L.FovPanel_BelowBpp;
            if (big) densityLine.Text += L.FovPanel_MorePixelsThanMeasured;
            if (oneEngine) densityLine.Text += string.Format(L.FovPanel_OneEncoderEngine, (1.3 * d.Mpx + 2.1).ToString("0", c));
            densityLine.ForeColor = thin || big || oneEngine ? Color.DarkGoldenrod : Color.DimGray;
            if (DensityMode == "sharp") densityLine.Text += L.FovPanel_SharpAsksMost;
            if (DensityMode == "bitrate" || !fovTick.Checked || d.Sliders == null) return;
            // the headset app's sliders that cover the restriction: the stream then covers less angle; what Sharper puts at the centre over that box
            var box = new[] { 0, 1, 2, 3 }.Select(k => PipelineModel.StreamDensity.AvpBoxAtFov1[k] * d.Sliders[k < 2 ? 0 : 1]).ToArray();
            var se = PipelineModel.StreamDensity.Eye("sharper", d.Golden ?? d.Eye, box, rm);
            sliderLine.Text = string.Format(L.FovPanel_OlderAppSliders, PipelineModel.StreamDensity.SliderText(d.Sliders));
        }

        static string DensityTip =>
                L.FovPanel_DensityTip;

        void FovLabelsText()
        {
            var u = Selected;
            // the sharper stream: the headset app's own FoV Scale (the slider of the 1.3.5 client), set by hand to what the profile recommends; with "Fit the stream to the headset's window" ticked below, the stream then covers only that angle at the same pixel density
            clientHint.Text = u != null && u.ClientScale > 0 && fovTick.Checked ? u.ClientScale.ToString("0.##", CultureInfo.InvariantCulture) + L.FovPanel_ScaleRecommended : "";
            if (clientFov == null)
            {
                fovNote.Text = fovTick.Checked ? L.FovPanel_OnNoHeadsetYet + RestartSentence
                                               : L.FovPanel_OffHeadsetUnknown;
                fovShare.Text = ""; UpdatePipeline(); return;
            }
            if (profiles.Count == 0)
            {
                fovNote.Text = L.FovPanel_NoProfileYet;
                fovShare.Text = ""; UpdatePipeline(); return;
            }
            var v = FovValues();
            var deg = string.Join(" / ", v.Select(x => (Math.Atan(x) * 180 / Math.PI).ToString("0.0", CultureInfo.InvariantCulture)));
            if (!fovTick.Checked)
            {
                fovNote.Text = L.FovPanel_OffHeadsetOwn + (new AppSettings() is var cs && cs.FovOverride && !cs.FovFits(clientFov) ? L.FovPanel_RestrictionOtherHeadset : "") + RestartSentence;
                fovShare.Text = "";
                RefreshSpend();
                UpdatePipeline();
                return;
            }
            fovNote.Text = string.Format(L.FovPanel_OnToldDegrees, deg) + RestartSentence;
            if (u != null && u.HasMask)   // the profile's mask (the line test's corner lines): 1.4-foundation gives it to the encoder (docs/PLAN_1_4_FOUNDATION.md F1), not to games
                fovNote.Text += string.Format(L.FovPanel_MaskHidden, (100 * FovMask.HiddenShare(u.TanLeft ?? u.Tan, u.MaskLeft)).ToString("0", CultureInfo.InvariantCulture), (100 * FovMask.HiddenShare(u.TanRight ?? u.Tan, u.MaskRight)).ToString("0", CultureInfo.InvariantCulture))
                    + (new AppSettings().EncodeProfile is var enc && EncodeProfiles.AsRendered(enc)
                       ? L.FovPanel_MaskUnusedFullFrame   // full-frame: the frame as rendered, the encoder does not use the mask (2.0.3)
                       : EncodeProfiles.Offered(enc)
                       ? string.Format(L.FovPanel_EncoderSpendsSettings, (EncodeProfiles.WholeFrame(enc) ? L.FovPanel_FullFrameWithMask : L.FovPanel_FoveatedFromMask))
                       : string.Format(L.FovPanel_EncoderSpendsLab, enc));
            double w0 = clientFov[0] + clientFov[1], h0 = clientFov[2] + clientFov[3];
            double w = v[0] + v[1], h = v[2] + v[3];
            fovShare.Text = string.Format(L.FovPanel_GameRendersShare, (100 * w * h / (w0 * h0)).ToString("0", CultureInfo.InvariantCulture));
            RefreshSpend();
            UpdatePipeline();
        }

        void FovStore(AppSettings st)
        {
            if (fovTick.Checked)
            {
                if (Selected != null) UserFovStore.Apply(Selected, st, clientFov, st.HeadsetName);
                StoreQuality(st);
            }
            else Json.Remove(st.Root, V + "fov_override");   // the saved values stay: ticking again brings them back
        }
        static readonly string[] FovKeys = { "fov_outer", "fov_inner", "fov_upper", "fov_lower" };

        void FovTickChanged()
        {
            if (loading) return;
            var st = new AppSettings();
            FovStore(st);
            Save(st, "field of view restriction " + (fovTick.Checked ? "on" : "off") + (fovTick.Checked && Selected != null ? " (" + Selected.Name + ")" : ""), Restart);
            FovLabels();
        }

        void ProfileChanged()
        {
            if (loading || Selected == null) return;
            var st = new AppSettings();
            if (fovTick.Checked) { FovStore(st); Save(st, "field of view profile " + Selected.Name, Restart); }
            else { Json.Set(st.Root, V + "fov_profile", Selected.Id); try { st.Save(); } catch { } }   // only remembered: nothing changes for the streamer
            FovLabels();
        }

        /// Writes the settings; a change that needs a streamer restart says so in the window's notice bar, which offers the restart (until 2.0 the streamer was closed).
        void Save(AppSettings st, string what, string when)
        {
            try { st.Save(); }
            catch (Exception e) { status.Text = L.FovPanel_CannotWriteSettings + e.Message; status.ForeColor = Color.Firebrick; return; }
            Log.Write("INFO", "fov: " + what + " (" + when + ")");
            // the foveation follows the choice: centred on the restriction window (or the whole frame when it is off), at the same bitrate; a choice counts as explicit, so numbers set by hand give way
            if (testEye == null && testClient == null && storePath == null) PipelineModel.PictureEdgesFoveation.ApplyToFiles(st, true);
            if (StreamerProc.Running && testEye == null && testClient == null)
            {
                status.Text = L.FovPanel_SavedAtRestart; status.ForeColor = Color.SeaGreen;
                StreamerProc.NeedsRestart(L.FovPanel_TheFieldOfView, LE.FovPanel_TheFieldOfView);
            }
            else { status.Text = L.FovPanel_Saved + RestartSentence; status.ForeColor = Color.SeaGreen; }
        }

        // ---- moved from the Advanced window: the quality row, the stream fit and the pipeline preview ----------------------------------------------------------

        static string FovTip =>
                L.FovPanel_FovTip;

        static string FitTip =>
                L.FovPanel_FitTip;

        /// The stream's per-eye size from the user's resolution settings (session.json: the negotiated cache the host reads too), null when unknown.
        static int[] ReadStreamEye()
        {
            try
            {
                var s = SessionCompiler.Preview(new AppSettings(), AppSettings.ReadClientFov());   // what the next streamer start compiles (the golden master is never changed by the restriction)
                var e = PipelineModel.StreamEye(s);
                return e ?? PipelineModel.StreamEye(Session.Load());
            }
            catch { return null; }
        }

        /// the preview block: the stage sizes and the warnings for the settings as they stand in this window (the override fields, the slider, the fit) and the files (encoder, session)
        void UpdatePipeline()
        {
            if (pipeLine == null) return;
            pipeWarn.Controls.Clear();
            var st = new AppSettings();
            if (clientFov == null || streamEye == null)
            {
                pipeLine.Text = L.FovPanel_PipelineNotKnown;
                pipeBand.Text = ""; fitNote.Text = "";
                return;
            }
            Dictionary<string, object> session;
            try { session = Session.Load(); } catch { session = new Dictionary<string, object>(); }
            var i = new PipelineModel.Inputs { Declared = clientFov, Eye = streamEye, ReferenceEye = st.StreamReferenceEye, ReferenceFov = st.StreamReferenceFov, Fit = fitTick.Checked, Quality = st.FovRenderQuality };
            if (fovTick.Checked) i.Rect = FovValues().Select((x, k) => Math.Min(x, clientFov[k])).ToArray();
            PipelineModel.ReadEncoder(st, session, i);
            if (testEye != null && i.Engines < 0) i.Engines = 3;   // the UI harness: a pretend GPU with three engines, so the strip line shows a number
            var r = PipelineModel.Compute(i);
            pipeLine.Text = PipelineModel.Summary(r);
            pipeBand.Text = PipelineModel.BandText(r);
            foreach (var w in r.Warnings) { var l = Ui.Line(w); l.ForeColor = Color.Firebrick; l.MaximumSize = new Size(WrapWidth, 0); l.Margin = new Padding(0, 0, 3, 0); pipeWarn.Controls.Add(l); }
            foreach (var w in r.Info) { var l = Ui.Line(w); l.ForeColor = Color.DimGray; l.MaximumSize = new Size(WrapWidth, 0); l.Margin = new Padding(0, 0, 3, 0); pipeWarn.Controls.Add(l); }
            foreach (Control c in pipeWarn.Controls) Ui.LateScale(c, this);
            var refEye = st.StreamReferenceEye; var refFov = st.StreamReferenceFov;
            if (!fitTick.Checked)
                fitNote.Text = refEye != null ? string.Format(L.FovPanel_FitOffWithReference, streamEye[0], streamEye[1], refEye[0], refEye[1])
                    : string.Format(L.FovPanel_FitOffNoReference, streamEye[0], streamEye[1]);
            else if (refEye != null && refFov != null)
                fitNote.Text = string.Format(L.FovPanel_FitOn, r.FitEye[0], r.FitEye[1], string.Join(" / ", clientFov.Select(x => x.ToString("0.00", CultureInfo.InvariantCulture))), refEye[0], refEye[1 ], string.Join(" / ", refFov.Select(x => x.ToString("0.00", CultureInfo.InvariantCulture))));
            else fitNote.Text = L.FovPanel_FitOnNoReference;
        }

        /// the fit tick: saves the density reference if there is none and the switch (the stream size itself is compiled into session.json at the streamer start)
        void FitChanged()
        {
            if (loading || clientFov == null) return;
            var st = new AppSettings();
            if (fitTick.Checked)
            {
                if ((st.StreamReferenceEye == null || st.StreamReferenceFov == null) && Session.Load() != null) { st.StreamReferenceEye = PipelineModel.SessionEye(Session.Load()) ?? streamEye; st.StreamReferenceFov = clientFov; }
                st.StreamFitWindow = true;
            }
            else
            {
                st.StreamFitWindow = false;
                Json.Remove(st.Root, "video.stream_fit_eye");   // an older release kept the fit size here; SessionCompiler computes it at every start now: the key leaves the file
            }
            StoreQuality(st);
            Save(st, "stream fit " + (fitTick.Checked ? "on" : "off"), Restart);
            streamEye = testEye ?? ReadStreamEye();
            FovLabels();
        }

        /// the engine's quality (video.fov_render_quality) from the percentage chosen, for the stream size and the box as they stand; untouched when they are not known yet
        void StoreQuality(AppSettings st)
        {
            if (!fovTick.Checked) return;
            var plan = CurrentPlan();
            if (plan != null) Json.Set(st.Root, V + "fov_render_quality", plan.Quality);
        }

        /// the headset's box for the plan: the one it declared, else (a Vision Pro before its first start) Apple's frustum from the profile's map
        double[] PlanFov()
        {
            if (clientFov != null) return clientFov;
            var st = new AppSettings();
            if (AppSettings.KindOf(st.HeadsetName) != HeadsetKind.VisionPro) return null;
            return PipelineModel.RateMapFoveation.Load(PipelineModel.PictureEdgesFoveation.ProfilePath)?.P;
        }

        /// what the game would render without the restriction: the resolution declared in Settings, else the headset profile's own (3648 x 3200 for a Vision Pro)
        int[] ReferenceEye()
        {
            var st = new AppSettings();
            if (st.RenderReferenceEye != null) return st.RenderReferenceEye;
            if (testClient != null) return new[] { 3552, 3200 };   // the UI harness: a pretend Vision Pro
            if (AppSettings.KindOf(st.HeadsetName) != HeadsetKind.VisionPro) return null;
            return PipelineModel.RateMapFoveation.Load(PipelineModel.PictureEdgesFoveation.ProfilePath)?.RecommendedEye;
        }

        PipelineModel.RenderPlan.Plan CurrentPlan()
        {
            var fov = PlanFov();
            if (!fovTick.Checked || Selected == null || fov == null || streamEye == null) return null;
            return PipelineModel.RenderPlan.Make(ReferenceEye(), fov, FovValues().Zip(fov, (a, b) => Math.Min(a, b)).ToArray(), streamEye, spendTick.Checked ? (double)spendBox.Value : 0, aboveTick.Checked);
        }

        /// the savings against what the game would have rendered without the restriction, and the range of the percentage
        void RefreshSpend()
        {
            bool restricted = fovTick.Checked;
            var plan = CurrentPlan();
            spendInfo.Visible = spendRange.Visible = restricted && !densityOn;
            spendTick.Enabled = restricted && plan != null;
            if (!restricted) { spendInfo.Text = ""; spendRange.Text = ""; return; }
            if (plan == null)
            {
                spendInfo.Text = L.FovPanel_SavingsShownLater;
                spendRange.Text = ""; return;
            }
            fovShare.Text = "";   // the saving against your declared resolution (below) replaces the share of the whole view
            string mp(double v) => v.ToString("0.0", CultureInfo.InvariantCulture);
            string sz(int[] z) => z[0] + " \u00D7 " + z[1];
            spendInfo.Text = string.Format(L.FovPanel_SavingSummary, sz(plan.Reference), mp(plan.ReferenceMpx), sz(plan.Chosen), mp(plan.ChosenMpx), plan.SavingPct.ToString("0", CultureInfo.InvariantCulture));
            loading = true;
            try
            {
                spendBox.Minimum = Math.Max(1, (decimal)Math.Ceiling(plan.FloorPct)); spendBox.Maximum = Math.Max(spendBox.Minimum, (decimal)Math.Floor(plan.MaxPct));
                spendBox.Value = Math.Max(spendBox.Minimum, Math.Min(spendBox.Maximum, spendBox.Value));
            }
            finally { loading = false; }
            bool room = spendBox.Maximum > spendBox.Minimum;
            spendTick.Enabled = room; if (!room) { spendBox.Enabled = aboveTick.Enabled = false; }
            else { spendBox.Enabled = aboveTick.Enabled = spendTick.Checked; }
            if (!room) { spendRange.Text = string.Format(L.FovPanel_NothingToChoose, sz(plan.Reference), sz(plan.Chosen)); return; }
            spendRange.Text = (spendTick.Checked ? "" : L.FovPanel_NowTheMinimum) + string.Format(L.FovPanel_SpendRange, spendBox.Minimum.ToString("0", CultureInfo.InvariantCulture), spendBox.Maximum.ToString("0", CultureInfo.InvariantCulture), (aboveTick.Checked || plan.CeilingPct < 100 ? L.FovPanel_StreamOwnSize + sz(plan.Ceiling) : string.Format(L.FovPanel_PixelForPixelWith, sz(plan.Reference), sz(plan.PixelForPixel))), sz(plan.PixelForPixel));
        }

        void ScheduleCommit(bool now) { commitTimer.Stop(); if (now) CommitSpend(); else commitTimer.Start(); }

        /// one write for one decision: the percentage and its tick go to the settings with the quality the engine takes, the streamer is closed once as for any restart-needing change
        void CommitSpend()
        {
            commitTimer.Stop();
            if (loading) return;
            var st = new AppSettings();
            st.RenderSpendPct = spendTick.Checked ? (double)spendBox.Value : 0;
            st.RenderAboveStream = aboveTick.Checked;
            StoreQuality(st);
            Save(st, "game render " + (spendTick.Checked ? spendBox.Value + " % of pixel for pixel" : "at the minimum (the stream's own density)"), Restart);
            FovLabels();
        }

        static string SpendTip =>
                L.FovPanel_SpendTip;
    }
}

-- OSmund Mobile WirePlumber Audio Routing (Cirrus Logic CS35L41 Stereo + Earpiece + VoLTE Call + BT LDAC)
rule = {
  matches = {
    {
      { "node.name", "matches", "alsa_output.*cs35l41*" },
    },
    {
      { "node.name", "matches", "alsa_output.*" },
    },
  },
  apply_properties = {
    ["audio.rate"] = 48000,
    ["api.alsa.period-size"] = 256,
    ["session.suspend-timeout-seconds"] = 3,
    ["priority.session"] = 1200,
  },
}
table.insert(alsa_monitor.rules, rule)

"""The alignment gate must distrust a zero exit without a complete, validated receipt.

Receipt content rules live in the Rust validator (cargo xtask alignment
validate-report) and its own tests in engine/xtask/src/alignment. These tests
cover the gate's trust boundary: what it runs and what it accepts.
"""
import copy
import json
from pathlib import Path
import shlex
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import gates

REQUIRED_MAPS = tuple(
    f'bf1_{name}' for name in 'bes1 bes2 end1 geo1 hot1 kam1 kas1 kas2 nab1 nab2 rhn1 rhn2 tat2 yav1 yav2'.split()
) + tuple(
    f'bf2_{name}' for name in 'cor1 dag1 dea1 end1 fel1 geo1 hot1 kam1 kas2 mus1 myg1 nab2 pol1 tan1 tat3 uta1 yav1 spa1 spa3 spa6 spa7 spa8 spa9'.split()
) + ('tat1', 'tat2')


class AlignmentReceipt(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.g = object.__new__(gates.Gates)
        self.g.tree = str(self.root)
        self.g.out = str(self.root)
        self.g.env = {}
        self.g.rows = []
        self.g.alignment_reference = str(self.root / 'reference')
        self.g.alignment_cases = [f'xbox={self.root / "source"}']
        ancillary = dict(status='pass', complete=True)
        self.receipt = dict(schema=2, complete=True, method='continuous_surface_certificates', tolerance_m=.01,
                            reference=self.g.alignment_reference, source_paths={'xbox': str(self.root / 'source')},
                            maps=[dict(source='xbox', map=key, placements=1, extra_source_placements=0,
                                       counts={'pass': 1}, objects=[dict(status='pass', index=0)],
                                       terrain=copy.deepcopy(ancillary), attachment=copy.deepcopy(ancillary))
                                  for key in REQUIRED_MAPS])
        self.commands = []

    def execute(self, receipt=None, raw=None, validator_rc=0, validator_out=''):
        def helper(cmd, _cwd, _env, out_file, *_args, **_kwargs):
            self.commands.append(shlex.split(cmd))
            if 'validate-report' in cmd:
                Path(out_file).write_text(validator_out)
                return validator_rc
            if receipt is not None:
                (self.root / 'alignment.json').write_text(json.dumps(receipt))
            elif raw is not None:
                (self.root / 'alignment.json').write_text(raw)
            return 0
        with patch.object(gates, 'sh', side_effect=helper):
            self.g.g_alignment()
        return self.g.rows[-1]['verdict']

    def test_default_cli_runs_alignment(self):
        with patch.object(sys,'argv',['gates.py','--out',str(self.root)]), patch.object(gates,'run',return_value=[]) as run:
            with self.assertRaises(SystemExit) as result:
                gates.main()
        self.assertEqual(result.exception.code,0)
        self.assertIn('alignment',run.call_args.args[1])

    def test_landing_filter_keeps_automatically_required_alignment(self):
        import gate_policy as land
        self.assertEqual(land.landing_gate_groups({'map','alignment'}),['map','alignment'])

    def test_required_alignment_without_configured_roots_fails(self):
        self.g.alignment_reference=None
        self.g.g_alignment()
        self.assertEqual(self.g.rows[-1]['verdict'],'FAIL')

    def test_auto_groups_keeps_alignment_for_every_surface_consumer_change(self):
        for path in ('engine/crates/bake/src/lib.rs','engine/crates/game/src/viewer/scene.rs',
                     'engine/crates/core/src/collision.rs','engine/crates/render/src/main.wgsl',
                     'engine/crates/manifest/src/lib.rs','engine/xtask/src/alignment/collision_check.rs',
                     'engine/xtask/src/alignment/fingerprint.rs','engine/xtask/data/alignment_known.toml',
                     'engine/xtask/src/version/terrain_play.rs',
                     'engine/Cargo.lock','engine/Cargo.toml','scripts/data/terrain_play.json'):
            with self.subTest(path=path), patch.object(gates,'changed_files',return_value=[path]):
                self.assertIn('alignment',gates.auto_groups('unused','base')[0])

    def test_alignment_environment_supplies_legacy_landing_inputs(self):
        from types import SimpleNamespace
        import os
        args=SimpleNamespace(tree=str(self.root),target=str(self.root/'target'),out=str(self.root/'env'),
                             bake_groups=[],parity_allow=None,keep_goldens=False,golden_groups='none')
        with patch.dict(os.environ,OPENBF_ALIGNMENT_REFERENCE='/bakes/ps2',
                        OPENBF_ALIGNMENT_CASES='xbox=/bakes/xbox "pc1=/bakes/a pc source"'):
            g=gates.Gates(args)
        self.assertEqual(g.alignment_reference,'/bakes/ps2')
        self.assertEqual(g.alignment_cases,['xbox=/bakes/xbox','pc1=/bakes/a pc source'])

    def test_check_and_validator_receive_the_same_roots(self):
        self.g.alignment_cases = [f'xbox={self.root / "source"}', 'pc1=/bakes/a pc source']
        self.receipt['source_paths']['pc1'] = '/bakes/a pc source'
        self.assertEqual(self.execute(self.receipt), 'PASS')
        check, validate = self.commands
        self.assertEqual(check[check.index('alignment') + 1], 'check')
        self.assertEqual(validate[validate.index('alignment') + 1], 'validate-report')
        for cmd in (check, validate):
            self.assertIn('--locked', cmd)
            self.assertEqual(cmd[cmd.index('--reference') + 1], self.g.alignment_reference)
            self.assertEqual([cmd[i + 1] for i, v in enumerate(cmd) if v == '--case'], self.g.alignment_cases)
        self.assertEqual(validate[validate.index('--report') + 1], str(self.root / 'alignment.json'))

    def test_zero_helper_without_output_fails(self):
        self.assertEqual(self.execute(), 'FAIL')
        self.assertEqual(len(self.commands), 1)

    def test_truncated_json_fails(self):
        self.assertEqual(self.execute(raw='{"complete":'), 'FAIL')

    def test_validator_problem_fails_and_is_reported(self):
        self.assertEqual(self.execute(self.receipt, validator_rc=1,
                                      validator_out='missing continuous camera visibility certificate\n'), 'FAIL')
        self.assertIn('missing continuous camera visibility certificate', self.g.rows[-1]['value'])

    def test_validator_failure_without_output_fails(self):
        self.assertEqual(self.execute(self.receipt, validator_rc=101), 'FAIL')
        self.assertIn('validator exit 101', self.g.rows[-1]['value'])

    def test_validator_output_alone_does_not_fail_a_zero_exit(self):
        self.assertEqual(self.execute(self.receipt, validator_out='\n'), 'PASS')

    def test_offender_fails_even_with_a_valid_receipt(self):
        self.receipt['maps'][0].update(counts={'offender': 1}, objects=[{'status': 'offender'}])
        self.assertEqual(self.execute(self.receipt), 'FAIL')

    def test_unmeasured_fails_even_with_a_valid_receipt(self):
        self.receipt['maps'][0].update(counts={'unmeasured': 1}, objects=[{'status': 'unmeasured'}])
        self.assertEqual(self.execute(self.receipt), 'FAIL')

    def test_extra_placements_fail(self):
        self.receipt['maps'][0]['extra_source_placements'] = 1
        self.assertEqual(self.execute(self.receipt), 'FAIL')

    def test_map_error_fails(self):
        self.receipt['maps'][0]['error'] = 'unreadable bake'
        self.assertEqual(self.execute(self.receipt), 'FAIL')

    def test_missing_terrain_certificate_cannot_pass(self):
        del self.receipt['maps'][0]['terrain']
        self.assertEqual(self.execute(self.receipt), 'FAIL')

    def test_missing_attachment_certificate_cannot_pass(self):
        del self.receipt['maps'][0]['attachment']
        self.assertEqual(self.execute(self.receipt), 'FAIL')

    def test_unmeasured_attachment_cannot_pass(self):
        self.receipt['maps'][0]['attachment'].update(status='unmeasured', complete=False)
        self.assertEqual(self.execute(self.receipt), 'FAIL')

    def test_malformed_valid_json_fails_closed(self):
        self.assertEqual(self.execute(raw='[1, 2]'), 'FAIL')
        self.assertEqual(self.execute({'maps': [None]}), 'FAIL')

    def test_complete_clean_report_passes(self):
        self.assertEqual(self.execute(self.receipt), 'PASS')
        self.assertIn('40 source/maps', self.g.rows[-1]['value'])


if __name__ == '__main__':
    unittest.main()

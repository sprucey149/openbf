"""export_public refuses correction tables that could carry game data.

Moved from test_gameplay_corrections.py when gameplay_corrections.py was ported to
cargo xtask gameplay corrections. These cases test export_public.py, not the generator.
"""
import copy
import hashlib
import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import export_public as export


class c:
    """The two generator helpers these cases used. The values here are exact
    f32 numbers, so the generator's float compaction is a no-op on them."""

    @staticmethod
    def encoded(value):
        return (json.dumps(value, separators=(",", ":"), allow_nan=False) + "\n").encode()

    @staticmethod
    def digest(value):
        return hashlib.sha256(value).hexdigest()


def correction():
    return {'schema': 2, 'reference': 'ps2-v1', 'game': 'bf1', 'platform': 'pc',
            'presentation_hashes': [], 'files': [{'file': 'map/map1.lvl', 'sha256': 'a' * 64,
                'terrain': [{'scope': [], 'name': 'ground', 'ordinal': 0,
                    'grid_size': 64, 'grid_unit': 1, 'height_scale': 0.5,
                    'boundaries': [[[-50, -50], [50, -50], [50, 50], [-50, 50]]],
                    'height_samples': [[x, z, 1] for x in range(20) for z in range(20)]}]}]}


class ExportCorrectionTests(unittest.TestCase):
    path = 'engine/crates/manifest/data/gameplay/corrections-v1/bf1-pc.json'

    def test_water_mask_export_checks_bounds_order_and_fingerprint(self):
        doc = correction()
        row = doc["files"][0]
        row["file"] = "kas/kas1.lvl"
        row["terrain"][0].update(grid_size=256, grid_unit=8)
        row["terrain"][0]["boundaries"] = [[[-64, -64], [64, -64], [64, 64], [-64, 64]]]
        row["terrain"][0]["height_samples"] = []
        cells = bytearray([1]) * (64 * 64)
        start = 31 * 64 + 31
        cells[start:start + 2] = bytes(2)
        row["water_mask"] = {"grid": 64, "dry_runs": [[31, 31, 2]], "sha256": c.digest(cells)}
        self.assertEqual(export.generated_data_problems(self.path, c.encoded(doc)), [])
        outer = c.digest(bytes([0] + [1] * (len(cells) - 1)))
        overlap = c.digest(bytes([1] * start + [0, 0, 0] + [1] * (len(cells) - start - 3)))
        odd = c.digest(bytes([1] * 40 + [0] + [1] * 40))
        for changes in ({"dry_runs": [[0, 0, 1]], "sha256": outer},
                        {"dry_runs": [[31, 31, 2], [31, 32, 2]], "sha256": overlap},
                        {"dry_runs": [[31, 31, 0]]},
                        {"grid": 9, "dry_runs": [[4, 4, 1]], "sha256": odd},
                        {"sha256": "a" * 64}, {"grid": True}):
            with self.subTest(changes=changes):
                invalid = copy.deepcopy(doc)
                invalid["files"][0]["water_mask"].update(changes)
                self.assertTrue(any("water mask correction" in error
                                    for error in export.generated_data_problems(self.path, c.encoded(invalid))))
        for changes in (
            {"grid_unit": 4},
            {"boundaries": [[[-64, -64], [-20, -64], [-20, -16], [-12, -16], [-12, -64],
                              [64, -64], [64, 64], [-64, 64]]]},
        ):
            with self.subTest(changes=changes):
                invalid = copy.deepcopy(doc)
                invalid["files"][0]["terrain"][0].update(changes)
                self.assertTrue(any("water mask correction" in error
                                    for error in export.generated_data_problems(self.path, c.encoded(invalid))))

    def test_water_removal_only_accepts_resource_locators(self):
        data = correction()
        row = data['files'][0]
        row['remove_water'] = [{'scope': [], 'name': 'ground', 'ordinal': 0}]
        self.assertEqual(export.generated_data_problems(self.path, c.encoded(data)), [])
        row['remove_water'][0]['payload'] = [0] * 300
        self.assertTrue(any('water removal locator' in p for p in export.generated_data_problems(self.path, c.encoded(data))))
        row['remove_water'] = None
        self.assertTrue(any('water removal list' in p for p in export.generated_data_problems(self.path, c.encoded(data))))

    def test_approved_in_bounds_heights_can_exceed_old_numeric_block_limit(self):
        self.assertEqual(export.generated_data_problems(self.path, c.encoded(correction())), [])

    def test_out_of_bounds_height_and_foreign_shape_key_are_refused(self):
        data = correction()
        data['files'][0]['terrain'][0]['height_samples'][0][0] = 100
        self.assertTrue(any('outside playable' in p for p in export.generated_data_problems(self.path, c.encoded(data))))
        data = correction()
        data['files'][0]['terrain'][0]['vertices'] = [[0, 0, 0]]
        self.assertTrue(any('schema' in p for p in export.generated_data_problems(self.path, c.encoded(data))))

    def test_a_height_may_reach_one_cell_past_the_line_and_no_further(self):
        # correction() has cells of 1 and a boundary ending at 50.
        data = correction()
        data['files'][0]['terrain'][0]['height_samples'] = [[51, 0, 1]]
        self.assertEqual(export.generated_data_problems(self.path, c.encoded(data)), [])
        data['files'][0]['terrain'][0]['height_samples'] = [[52, 0, 1]]
        self.assertTrue(any('outside playable' in p for p in export.generated_data_problems(self.path, c.encoded(data))))

    def test_a_row_cannot_widen_its_own_reach_with_a_larger_cell(self):
        data = correction()
        data['files'][0]['terrain'][0]['grid_unit'] = 100000
        data['files'][0]['terrain'][0]['height_samples'] = [[5000, 0, 1]]
        self.assertTrue(any('height grid' in p for p in export.generated_data_problems(self.path, c.encoded(data))))

    def test_ordinary_mesh_blocks_and_private_paths_remain_refused(self):
        data = correction()
        data['files'][0]['classes'] = [[x, x, x] for x in range(500)]
        self.assertTrue(any('asset-shaped' in p for p in export.generated_data_problems(self.path, c.encoded(data))))
        self.assertTrue(export.problems_in('engine/private-gameplay/corrections-v1/mesh.json', b'{}'))

    def test_a_program_table_cannot_carry_a_mesh_outright(self):
        path = 'engine/crates/manifest/data/gameplay/corrections-v1/bf1-pc-programs.json'
        table = {'schema': 2, 'reference': 'ps2-v1', 'game': 'bf1', 'platform': 'pc', 'skeleton': [], 'route': [], 'bank': [],
                 'collision': [{'n': 'mesh', 'b': [0] * 6, 'v': [4, 1, 2, 3] * 5000, 'p': []}]}
        self.assertTrue(export.generated_data_problems(path, c.encoded(table)))
        table['collision'][0]['v'] = [4, 1, 2, 3] * 3
        self.assertEqual(export.generated_data_problems(path, c.encoded(table)), [])
        table['collision'][0]['v'] = [9, 1, 2, 3]
        self.assertTrue(export.generated_data_problems(path, c.encoded(table)))
        table['collision'][0]['v'] = []
        table['route'] = [[[1, *range(9000)]]]
        self.assertTrue(any('route words' in p for p in export.generated_data_problems(path, c.encoded(table))))

    def program_problems(self, **parts):
        table = {'schema': 2, 'reference': 'ps2-v1', 'game': 'bf1', 'platform': 'pc', 'collision': [], 'skeleton': [], 'route': [], 'bank': [], **parts}
        return export.generated_data_problems('engine/crates/manifest/data/gameplay/corrections-v1/bf1-pc-programs.json', c.encoded(table))

    def test_moving_one_vertex_counts_as_writing_it(self):
        moves = [n for i in range(10001) for n in (1, 0, 1, 1.5, 2.5, i)]
        meshes = [{'n': 'mesh', 'b': [0] * 6, 'v': moves[at:at + 6 * 2000], 'p': []} for at in range(0, len(moves), 6 * 2000)]
        self.assertTrue(any('vertices written outright' in p for p in self.program_problems(collision=meshes)))

    def test_a_stream_that_is_not_numbers_is_refused_not_a_crash(self):
        self.assertTrue(self.program_problems(collision=[{'n': 'mesh', 'b': [0] * 6, 'v': [[1]], 'p': []}]))

    def test_a_clip_or_bone_cannot_hide_text(self):
        bank = lambda *clips: [{'name': 'a', 'size': 0, 'version': 0, 'spare': 0, 'clips': list(clips)}]
        self.assertEqual(self.program_problems(bank=bank({'from': 0}, {'from': 1, 'mask': [1, 2], 'roots': [[0, 0, 0, 0, 1, [[]] * 7]]})), [])
        self.assertTrue(self.program_problems(bank=bank({'from': 0, 'payload': 'aGVsbG8gd29ybGQ'})))
        self.assertTrue(self.program_problems(bank=bank({'from': 0, 'roots': [['text', 0, 0, 0, 1, [[]] * 7]]})))
        skeleton = lambda *bones: [{'name': 's', 'bones': list(bones)}]
        self.assertEqual(self.program_problems(skeleton=skeleton(0, [1, [0] * 12], ['bone_a', '', [0] * 12])), [])
        self.assertTrue(self.program_problems(skeleton=skeleton(['aGVsbG8gd29ybGQ' * 40, '', [0] * 12])))
        self.assertTrue(self.program_problems(skeleton=skeleton(['bone_a', ['not', 'text'], [0] * 12])))

    def test_root_tracks_and_bones_have_a_cap_too(self):
        roots = [[0, 0, 0, 0, 1, [[]] * 7]] * 101
        bank = [{'name': 'a', 'size': 0, 'version': 0, 'spare': 0, 'clips': [{'from': 0, 'roots': roots}]}]
        self.assertTrue(any('animation tracks' in p for p in self.program_problems(bank=bank)))
        skeleton = [{'name': 's', 'bones': [[0, [0] * 12]] * 601}]
        self.assertTrue(any('skeleton bones' in p for p in self.program_problems(skeleton=skeleton)))

    def test_height_fills_cover_the_simulation_grid_and_no_further(self):
        # correction() has a 64-cell grid of unit 1: x and z run from -32 to 31 (z from -31 to 32).
        data = correction()
        terrain = data['files'][0]['terrain'][0]
        terrain['height_fills'] = [[-32, -31, 64, 64, 2.5]]
        self.assertEqual(export.generated_data_problems(self.path, c.encoded(data)), [])
        for fill in ([-33, 0, 1, 1, 2.5], [31, 0, 2, 1, 2.5], [0, 32, 1, 2, 2.5], [0.5, 0, 1, 1, 2.5], [5000, 0, 1, 1, 2.5]):
            terrain['height_fills'] = [fill]
            self.assertTrue(any('height fill' in p for p in export.generated_data_problems(self.path, c.encoded(data))), fill)
        terrain['height_fills'] = [[0, 0, 1, 1, 2.5]]
        terrain['boundaries'] = []
        terrain['height_samples'] = []
        self.assertTrue(any('height fill' in p for p in export.generated_data_problems(self.path, c.encoded(data))))

    def test_a_region_setting_holds_only_shadow_numbers(self):
        data = correction()
        world = {'scope': [], 'name': 'w', 'ordinal': 0, 'records': [{'region_setting': 'shadow02 d=0.5 c=35,138,17'}]}
        data['files'][0]['world'] = [world]
        self.assertEqual(export.generated_data_problems(self.path, c.encoded(data)), [])
        world['records'][0]['region_setting'] = 'a whole sentence of text that is not a setting'
        self.assertTrue(export.generated_data_problems(self.path, c.encoded(data)))

    def test_render_height_fields_are_bounded_quantized_and_not_gameplay_fields(self):
        path='engine/crates/manifest/data/gameplay/corrections-v1/bf1-pc.json'
        doc=correction();row=doc['files'][0]['terrain'][0]
        row['height_samples']=[]
        row['boundaries']=[[[-1,-1],[1,-1],[1,1],[-1,1]]]
        row['render_grid_size']=64
        row['render_height_fills']=[[-32,-31,2,2,1.0]]
        self.assertEqual(export.generated_data_problems(path,c.encoded(doc)),[])
        # These same distant values are still refused as simulation heights.
        gameplay=copy.deepcopy(doc);gameplay['files'][0]['terrain'][0]['height_samples']=[[-32,-31,1.0]]
        self.assertTrue(export.generated_data_problems(path,c.encoded(gameplay)))
        for fills in ([[-33,-31,1,1,1.0]],[[-32,-31,65,1,1.0]],
                      [[-32,-31,1,1,1.25]],[[-32,-31,1,1,1.0],[-32,-31,1,1,1.0]],
                      [[-32,-31,True,1,1.0]]):
            broken=copy.deepcopy(doc);broken['files'][0]['terrain'][0]['render_height_fills']=fills
            self.assertTrue(export.generated_data_problems(path,c.encoded(broken)),fills)
        broken=copy.deepcopy(doc);broken['files'][0]['terrain'][0]['render_grid_size']=1025
        self.assertTrue(export.generated_data_problems(path,c.encoded(broken)))

    def test_generated_tables_pass_without_scrub_changes(self):
        root = Path(__file__).resolve().parents[2]
        for path in sorted((root / 'engine/crates/manifest/data/gameplay/corrections-v1').glob('*.json')):
            with self.subTest(path=path.name):
                raw = path.read_bytes()
                relative = path.relative_to(root).as_posix()
                self.assertEqual(export.generated_data_problems(relative, raw), [])
                self.assertEqual(export.scrub(relative, raw.decode()).encode(), raw)


if __name__ == '__main__':
    unittest.main()

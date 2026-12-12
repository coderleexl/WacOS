#!/usr/bin/env python3
"""CPU path tests for native readiness and retaining failed cycle evidence."""
import unittest

from genie_native_ui import AfterEvidenceFailure, collect_cycle_evidence, ready_native_windows


class CycleCollection(unittest.TestCase):
    def test_successful_readiness_snapshot_is_not_queried_again(self):
        calls = []

        def mapped():
            calls.append(True)
            if len(calls) > 1:
                raise AssertionError('The root disappeared on a second query')
            return {10: 'WacOS Linux', 11: 'Finder fixture', 12: 'WacOS Dock'}

        def wait(predicate, _message, _timeout):
            self.assertTrue(predicate())

        snapshot = ready_native_windows(wait, mapped, 'Finder')
        self.assertEqual(snapshot[10], 'WacOS Linux')
        self.assertEqual(snapshot[11], 'Finder fixture')
        self.assertEqual(len(calls), 1)

    def test_readiness_does_not_combine_root_and_subject_from_different_reads(self):
        snapshots = iter([{10: 'WacOS Linux'}, {11: 'Finder fixture'},
                          {10: 'WacOS Linux', 11: 'Finder fixture'}])
        def wait(predicate, _message, _timeout):
            self.assertFalse(predicate())
            self.assertFalse(predicate())
            self.assertTrue(predicate())
        self.assertEqual(len(ready_native_windows(wait, lambda: next(snapshots), 'Finder')), 2)

    def run_callbacks(self, failure_stage=None, error_type=AssertionError, allowed=True):
        events, result = [], {'passed': False, 'checks': {}}
        def callback(stage):
            def execute():
                events.append(stage)
                if failure_stage == stage:
                    raise error_type('preserved failure at ' + stage)
                if stage == 'source':
                    result['passed'] = True
                    result['checks']['actual_source_cycle_completed'] = True
                if stage == 'safety':
                    return {'allowed': allowed, 'actual_native_observation': True}
            return execute
        return events, result, lambda: collect_cycle_evidence(
            callback('source'), callback('identities'), callback('after'),
            callback('safety'), callback('failure_capture'), result)

    def test_safe_post_evidence_failure_retained_then_next_cycle_can_complete(self):
        events, first, run = self.run_callbacks('after', AfterEvidenceFailure)
        self.assertFalse(run())
        self.assertEqual(events, ['source', 'identities', 'after', 'safety', 'failure_capture'])
        self.assertFalse(first['passed'])
        self.assertTrue(first['continued_collection_after_failed_evidence'])
        self.assertIn('preserved failure', first['error'])
        _, second, run_second = self.run_callbacks()
        self.assertTrue(run_second())
        self.assertTrue(second['passed'])
        self.assertFalse(all(cycle['passed'] for cycle in (first, second)))

    def test_source_identity_generic_after_and_unsafe_failures_stop_immediately(self):
        for stage in ('source', 'identities', 'after'):
            with self.subTest(stage=stage):
                events, result, run = self.run_callbacks(stage)
                with self.assertRaisesRegex(AssertionError, 'preserved failure'):
                    run()
                self.assertFalse(result['passed'])
                self.assertNotIn('safety', events)
                self.assertNotIn('continued_collection_after_failed_evidence', result)
        events, result, run = self.run_callbacks('after', AfterEvidenceFailure, allowed=False)
        with self.assertRaises(AfterEvidenceFailure):
            run()
        self.assertEqual(events[-2:], ['safety', 'failure_capture'])
        self.assertFalse(result['passed'])
        self.assertNotIn('continued_collection_after_failed_evidence', result)


if __name__ == '__main__':
    unittest.main()

/**
 * Utility Functions Tests
 * 
 * Tests for PJS client utility functions and helpers.
 */

import { describe, test, expect } from '@jest/globals';
import {
  validateFrame,
  parseJsonPath,
  estimateObjectSize,
  formatBytes,
  formatDuration
} from '../../src/utils/index.js';
import { FrameType, Priority } from '../../src/types/index.js';

describe('Utility Functions', () => {
  describe('validateFrame', () => {
    test('should validate skeleton frame', () => {
      const frame = {
        frame_type: FrameType.Skeleton,
        priority: Priority.Critical,
        payload: { test: true },
        timestamp: Date.now()
      };

      expect(validateFrame(frame)).toBe(true);
    });

    test('should validate patch frame', () => {
      const frame = {
        frame_type: FrameType.Patch,
        priority: Priority.High,
        payload: {
          patches: [
            { path: '$.test', value: 'value', operation: 'set' }
          ]
        },
        timestamp: Date.now()
      };

      expect(validateFrame(frame)).toBe(true);
    });

    test('should validate complete frame', () => {
      const frame = {
        frame_type: FrameType.Complete,
        priority: Priority.Background,
        timestamp: Date.now()
      };

      expect(validateFrame(frame)).toBe(true);
    });

    test('should reject invalid frame type', () => {
      const frame = {
        frame_type: 'invalid',
        priority: Priority.Medium
      };

      expect(validateFrame(frame)).toBe(false);
    });

    test('should reject frame without priority', () => {
      const frame = {
        frame_type: FrameType.Skeleton,
        payload: {}
      };

      expect(validateFrame(frame)).toBe(false);
    });

    test('should reject skeleton frame without payload', () => {
      const frame = {
        frame_type: FrameType.Skeleton,
        priority: Priority.Critical
      };

      expect(validateFrame(frame)).toBe(false);
    });

    test('should reject patch frame without patches', () => {
      const frame = {
        frame_type: FrameType.Patch,
        priority: Priority.High
      };

      expect(validateFrame(frame)).toBe(false);
    });
  });

  describe('parseJsonPath', () => {
    test('should parse simple path', () => {
      const result = parseJsonPath('$.user.name');
      
      expect(result.isValid).toBe(true);
      expect(result.segments).toEqual(['user', 'name']);
      expect(result.errors).toHaveLength(0);
    });

    test('should parse array path', () => {
      const result = parseJsonPath('$.users[0].profile');
      
      expect(result.isValid).toBe(true);
      expect(result.segments).toEqual(['users[0]', 'profile']);
      expect(result.errors).toHaveLength(0);
    });

    test('should reject path not starting with $', () => {
      const result = parseJsonPath('user.name');
      
      expect(result.isValid).toBe(false);
      expect(result.errors).toContain('Path must start with "$.\"');
    });

    test('should detect empty segments', () => {
      const result = parseJsonPath('$.user..name');
      
      expect(result.isValid).toBe(false);
      expect(result.errors.some(e => e.includes('Empty segment'))).toBe(true);
    });

    test('should validate array indices', () => {
      const result = parseJsonPath('$.users[-1].name');
      
      expect(result.isValid).toBe(false);
      expect(result.errors.some(e => e.includes('Invalid array index'))).toBe(true);
    });
  });

  describe('estimateObjectSize', () => {
    test('should estimate size of primitive values', () => {
      expect(estimateObjectSize('hello')).toBe(10); // 5 chars * 2 bytes
      expect(estimateObjectSize(42)).toBe(8);
      expect(estimateObjectSize(true)).toBe(4);
      expect(estimateObjectSize(null)).toBe(0);
    });

    test('should estimate size of simple object', () => {
      const obj = { name: 'John', age: 30 };
      const size = estimateObjectSize(obj);
      
      // Should account for keys and values
      expect(size).toBeGreaterThan(0);
      expect(size).toBeLessThan(100);
    });

    test('should estimate size of array', () => {
      const arr = ['a', 'b', 'c'];
      const size = estimateObjectSize(arr);
      
      expect(size).toBeGreaterThan(0);
      expect(size).toBeLessThan(50);
    });

    test('should handle circular references', () => {
      const obj: any = { name: 'test' };
      obj.self = obj;
      
      // Should not throw or loop infinitely
      expect(() => estimateObjectSize(obj)).not.toThrow();
      expect(estimateObjectSize(obj)).toBeGreaterThan(0);
    });
  });

  describe('formatBytes', () => {
    test('should format bytes correctly', () => {
      expect(formatBytes(0)).toBe('0.0 B');
      expect(formatBytes(512)).toBe('512.0 B');
      expect(formatBytes(1024)).toBe('1.0 KB');
      expect(formatBytes(1536)).toBe('1.5 KB');
      expect(formatBytes(1048576)).toBe('1.0 MB');
      expect(formatBytes(1073741824)).toBe('1.0 GB');
    });
  });

  describe('formatDuration', () => {
    test('should format durations correctly', () => {
      expect(formatDuration(100)).toBe('100ms');
      expect(formatDuration(1500)).toBe('1.5s');
      expect(formatDuration(65000)).toBe('1m 5s');
      expect(formatDuration(3665000)).toBe('1h 1m');
    });
  });
});
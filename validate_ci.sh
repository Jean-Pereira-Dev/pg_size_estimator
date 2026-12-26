#!/bin/bash
# Legacy CI validation script - now calls the comprehensive validation

echo " Redirecting to comprehensive validation script..."
exec ./validate_before_commit.sh
